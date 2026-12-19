//! Serves the Radio web interface and the same receiver commands the app has,
//! so a browser (for example on an iPhone at home) can play on the receiver.
//!
//!   radio-server <ui-folder> [port]
//!
//! GET  /...            files from <ui-folder>
//! GET  /api/ping       {"ok":true}
//! POST /api/<command>  JSON arguments -> {"result": ...} or {"error": "..."}
//! Commands: discover_devices, add_device, device_status, device_power,
//! device_volume, play_on_device, stop_device, now_playing.

use radio_core::relay::{self, Equalizer, RelayServer};
use radio_core::{discover, player, probe_ip, receiver, Device};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct App {
    root: PathBuf,
    relay: Arc<RelayServer>,
    devices: Mutex<Vec<Device>>,
    /// Where known devices are kept between restarts.
    store: PathBuf,
    /// Recent receiver status, so several phones polling do not flood the receiver.
    status: Mutex<HashMap<String, (Instant, Value)>>,
    /// One play/stop at a time: receivers handle overlapping commands badly.
    op: Mutex<()>,
    /// Equalizer for receiver playback, kept in eq.json next to devices.json.
    eq: Mutex<Equalizer>,
    /// What each receiver was last asked to play (ip -> arguments), to apply a new equalizer.
    last: Mutex<HashMap<String, Value>>,
    /// Stations for the receiver's own preset buttons 1-9 ({name, url, logo}).
    presets: Mutex<Vec<Value>>,
}

impl App {
    /// Adds what a scan or probe found to what we already know. A device that
    /// missed one scan (busy, slow to answer) is kept, and a device is never
    /// downgraded: if this answer lacks the control or renderer part, the one
    /// we knew stays.
    fn merge(&self, found: &[Device]) -> Vec<Device> {
        let mut l = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        for f in found {
            match l.iter_mut().find(|x| x.ip == f.ip) {
                Some(k) => {
                    let (control, renderer) = (f.control.clone().or(k.control.clone()), f.renderer.clone().or(k.renderer.clone()));
                    *k = f.clone();
                    k.control = control;
                    k.renderer = renderer;
                }
                None => l.push(f.clone()),
            }
        }
        l.sort_by_key(|d| (d.control.is_none(), d.name.clone()));
        if let Ok(j) = serde_json::to_vec_pretty(&*l) {
            if let Some(dir) = self.store.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&self.store, j);
        }
        l.clone()
    }

    fn device(&self, ip: &str) -> Result<Device, String> {
        let cached = self.devices.lock().ok().and_then(|l| l.iter().find(|d| d.ip == ip).cloned());
        if let Some(d) = cached.as_ref().filter(|d| d.control.is_some() && d.renderer.is_some()) {
            return Ok(d.clone());
        }
        // Unknown, or known only in part: ask the device again.
        match probe_ip(ip) {
            Some(d) => Ok(self.merge(std::slice::from_ref(&d)).into_iter().find(|x| x.ip == ip).unwrap_or(d)),
            None => cached.ok_or_else(|| format!("No receiver answered at {ip}. Check that it is on and on the same Wi-Fi.")),
        }
    }

    /// Point relay slots 1-9 at the preset stations with the current equalizer.
    fn apply_slots(&self) {
        let eq = *self.eq.lock().unwrap_or_else(|e| e.into_inner());
        let p = self.presets.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for n in 1..=9u32 {
            let url = p.get(n as usize - 1).and_then(|v| v.get("url")).and_then(Value::as_str);
            relay::set_slot(n, url, Some(eq));
        }
    }

    fn forget_status(&self, ip: &str) {
        if let Ok(mut m) = self.status.lock() {
            m.remove(ip);
        }
    }

    fn command(&self, cmd: &str, a: &Value) -> Result<Value, String> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string).ok_or(format!("missing {k}"));
        let b = |k: &str| a.get(k).and_then(Value::as_bool).ok_or(format!("missing {k}"));
        match cmd {
            "discover_devices" => {
                let found = discover(Duration::from_secs(3));
                Ok(to(&self.merge(&found)))
            }
            "known_devices" => Ok(to(&*self.devices.lock().unwrap_or_else(|e| e.into_inner()))),
            "add_device" => {
                let ip = s("ip")?;
                let d = probe_ip(ip.trim()).ok_or_else(|| format!("No receiver or speaker answered at {ip}."))?;
                self.merge(std::slice::from_ref(&d));
                Ok(to(&d))
            }
            "device_status" => {
                let ip = s("ip")?;
                if let Some((at, v)) = self.status.lock().ok().and_then(|m| m.get(&ip).cloned()) {
                    if at.elapsed() < Duration::from_secs(2) {
                        return Ok(v);
                    }
                }
                let d = self.device(&ip)?;
                let c = d.control.ok_or("This device has no remote control protocol.")?;
                let v = to(&receiver::status(&c)?);
                if let Ok(mut m) = self.status.lock() {
                    m.insert(ip, (Instant::now(), v.clone()));
                }
                Ok(v)
            }
            "device_power" => {
                let ip = s("ip")?;
                let d = self.device(&ip)?;
                let c = d.control.ok_or("This device cannot be switched on remotely.")?;
                self.forget_status(&ip);
                receiver::power(&c, b("on")?)?;
                Ok(Value::Null)
            }
            "device_volume" => {
                let ip = s("ip")?;
                let d = self.device(&ip)?;
                let c = d.control.ok_or("Use the volume on the device itself.")?;
                self.forget_status(&ip);
                receiver::volume_step(&c, b("up")?)?;
                Ok(Value::Null)
            }
            "device_mute" => {
                let ip = s("ip")?;
                let d = self.device(&ip)?;
                let c = d.control.ok_or("This device cannot be muted remotely.")?;
                self.forget_status(&ip);
                receiver::mute(&c, b("on")?)?;
                Ok(Value::Null)
            }
            "play_on_device" => {
                let _one = self.op.lock().unwrap_or_else(|e| e.into_inner());
                let ip = s("ip")?;
                let d = self.device(&ip)?;
                let logo = a.get("logo").and_then(Value::as_str);
                let direct = a.get("direct").and_then(Value::as_bool).unwrap_or(false);
                let eq = *self.eq.lock().unwrap_or_else(|e| e.into_inner());
                let r = player::play_eq(&d, Some(&self.relay), &s("url")?, &s("title")?, logo, direct, Some(eq))?;
                if let Ok(mut l) = self.last.lock() {
                    l.insert(ip, a.clone());
                }
                Ok(to(&r))
            }
            "get_presets" => Ok(Value::Array(self.presets.lock().unwrap_or_else(|e| e.into_inner()).clone())),
            "set_presets" => {
                let list: Vec<Value> = a
                    .get("stations")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .filter(|v| v.get("url").and_then(Value::as_str).is_some_and(|u| u.starts_with("http")))
                            .take(9)
                            .map(|v| json!({ "name": v.get("name").cloned().unwrap_or(Value::Null), "url": v["url"], "logo": v.get("logo").cloned().unwrap_or(Value::Null) }))
                            .collect()
                    })
                    .unwrap_or_default();
                *self.presets.lock().unwrap_or_else(|e| e.into_inner()) = list.clone();
                let _ = std::fs::write(self.store.with_file_name("presets.json"), Value::Array(list.clone()).to_string());
                self.apply_slots();
                Ok(Value::Array(list))
            }
            "get_eq" => Ok(json!({ "eq": to(&*self.eq.lock().unwrap_or_else(|e| e.into_inner())), "available": relay::ffmpeg_available() })),
            "set_eq" => {
                let n = |k: &str| a.get(k).and_then(Value::as_i64).unwrap_or(0) as i32;
                let eq = Equalizer { bass: n("bass"), mid: n("mid"), treble: n("treble") }.clamped();
                *self.eq.lock().unwrap_or_else(|e| e.into_inner()) = eq;
                self.apply_slots();
                if let Some(dir) = self.store.parent() {
                    let _ = std::fs::write(dir.join("eq.json"), to(&eq).to_string());
                }
                // Restart what receivers are playing so the new sound is heard now.
                let replay: Vec<Value> = self.last.lock().map(|l| l.values().cloned().collect()).unwrap_or_default();
                for args in replay {
                    let _ = self.command("play_on_device", &args);
                }
                Ok(to(&eq))
            }
            "stop_device" => {
                let _one = self.op.lock().unwrap_or_else(|e| e.into_inner());
                if let (Ok(mut l), Some(ip)) = (self.last.lock(), a.get("ip").and_then(Value::as_str)) {
                    l.remove(ip);
                }
                let d = self.device(&s("ip")?)?;
                player::stop(&d)?;
                Ok(Value::Null)
            }
            "now_playing" => Ok(relay::now_playing(&s("url")?).map(Value::String).unwrap_or(Value::Null)),
            _ => Err(format!("unknown command {cmd}")),
        }
    }
}

fn to<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn reply(conn: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = conn.write_all(head.as_bytes());
    let _ = conn.write_all(body);
}

fn content_type(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn handle(app: &App, mut conn: TcpStream) {
    conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut r = BufReader::new(match conn.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    });
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    let mut len = 0usize;
    loop {
        let mut l = String::new();
        match r.read_line(&mut l) {
            Ok(0) | Err(_) => break,
            Ok(_) if l.trim().is_empty() => break,
            Ok(_) => {
                if let Some((k, v)) = l.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        len = v.trim().parse().unwrap_or(0).min(64 * 1024);
                    }
                }
            }
        }
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/").to_string();

    if path == "/api/ping" {
        return reply(&mut conn, "200 OK", "application/json", br#"{"ok":true}"#);
    }
    if let Some(cmd) = path.strip_prefix("/api/") {
        if method != "POST" {
            return reply(&mut conn, "405 Method Not Allowed", "text/plain", b"POST only");
        }
        let mut body = vec![0u8; len];
        if r.read_exact(&mut body).is_err() {
            return reply(&mut conn, "400 Bad Request", "text/plain", b"bad body");
        }
        let args: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let t0 = Instant::now();
        let (status, out) = match app.command(cmd, &args) {
            Ok(v) => ("200 OK", json!({ "result": v })),
            Err(e) => {
                eprintln!("{cmd} failed after {} ms: {e}", t0.elapsed().as_millis());
                ("500 Internal Server Error", json!({ "error": e }))
            }
        };
        if cmd != "now_playing" && cmd != "device_status" {
            eprintln!("{cmd} {} ms", t0.elapsed().as_millis());
        }
        return reply(&mut conn, status, "application/json; charset=utf-8", out.to_string().as_bytes());
    }
    if method != "GET" && method != "HEAD" {
        return reply(&mut conn, "405 Method Not Allowed", "text/plain", b"");
    }
    let rel = Path::new(path.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return reply(&mut conn, "404 Not Found", "text/plain", b"not found");
    }
    let mut file = app.root.join(rel);
    if path.ends_with('/') {
        file = file.join("index.html");
    }
    match std::fs::read(&file) {
        Ok(data) => reply(&mut conn, "200 OK", content_type(&file), &data),
        Err(_) => reply(&mut conn, "404 Not Found", "text/plain", b"not found"),
    }
}

// ---------------------------------------------------------------------------
// Internet radio portal for the receiver's own NET RADIO menu and preset buttons.
// The home DNS sends the receiver's vTuner requests here; everything is passed to
// the vTuner replacement service, and the top menu gets our nine preset stations
// first. Each one points at relay slot /slot/N, so preset button N always plays
// preset station N, even after the list changes.

fn xml_text(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            c if (c as u32) < 128 => o.push(c),
            c => o.push_str(&format!("&#{};", c as u32)),
        }
    }
    o
}

fn portal_items(app: &App, base: &str) -> (usize, String) {
    let p = app.presets.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut out = String::new();
    for (i, v) in p.iter().enumerate() {
        let n = i + 1;
        let name = v.get("name").and_then(Value::as_str).unwrap_or("Radio");
        out.push_str(&format!(
            "<Item>\r\n<ItemType>Station</ItemType>\r\n<StationId>99000{n}</StationId>\r\n<StationName>{n} {}</StationName>\r\n<StationUrl>{base}/slot/{n}</StationUrl>\r\n<StationDesc>Radio</StationDesc>\r\n<Logo></Logo>\r\n<StationFormat>Radio</StationFormat>\r\n<StationLocation>Home</StationLocation>\r\n<StationBandWidth>256</StationBandWidth>\r\n<StationMime>AAC</StationMime>\r\n<Relia>5</Relia>\r\n<Bookmark></Bookmark>\r\n</Item>\r\n",
            xml_text(name)
        ));
    }
    (p.len(), out)
}

/// Adds our stations to the top of a vTuner menu body.
fn inject(body: &str, count: usize, items: &str) -> Option<String> {
    if count == 0 || body.contains("Login Error") || body.contains("<ItemType>Previous</ItemType>") {
        return None;
    }
    let start = body.find("<ListOfItems>")? + "<ListOfItems>".len();
    let mut out = body[..start].to_string();
    let mut rest = &body[start..];
    // keep an item count in step, if the menu has one
    if let Some(i) = rest.find("<ItemCount>") {
        if rest[..i].trim().is_empty() {
            let j = rest.find("</ItemCount>")?;
            let n: usize = rest[i + "<ItemCount>".len()..j].trim().parse().unwrap_or(0);
            out.push_str(&format!("\r\n<ItemCount>{}</ItemCount>", n + count));
            rest = &rest[j + "</ItemCount>".len()..];
        }
    }
    out.push_str("\r\n");
    out.push_str(items);
    out.push_str(rest.trim_start_matches(['\r', '\n']));
    Some(out)
}

fn portal(app: &App, mut conn: TcpStream) {
    conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut r = BufReader::new(match conn.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    });
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    let mut headers = Vec::new();
    let mut len = 0usize;
    loop {
        let mut l = String::new();
        match r.read_line(&mut l) {
            Ok(0) | Err(_) => break,
            Ok(_) if l.trim().is_empty() => break,
            Ok(_) => {
                if let Some((k, v)) = l.split_once(':') {
                    let k = k.trim().to_string();
                    if k.eq_ignore_ascii_case("content-length") {
                        len = v.trim().parse().unwrap_or(0).min(1 << 20);
                    }
                    if !k.eq_ignore_ascii_case("connection") && !k.eq_ignore_ascii_case("proxy-connection") {
                        headers.push((k, v.trim().to_string()));
                    }
                }
            }
        }
    }
    let mut body = vec![0u8; len];
    if len > 0 && r.read_exact(&mut body).is_err() {
        return;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let upstream = std::env::var("RADIO_VTUNER_UPSTREAM").unwrap_or_else(|_| "23.238.115.210".into());
    let mut req = format!("{method} {path} HTTP/1.0\r\n");
    for (k, v) in &headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");
    let resp = (|| -> Result<Vec<u8>, String> {
        let addr = (upstream.as_str(), 80u16);
        let mut up = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
        up.set_read_timeout(Some(Duration::from_secs(15))).ok();
        up.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        up.write_all(&body).map_err(|e| e.to_string())?;
        let mut all = Vec::new();
        up.read_to_end(&mut all).map_err(|e| e.to_string())?;
        Ok(all)
    })();
    let all = match resp {
        Ok(a) => a,
        Err(e) => {
            eprintln!("portal {method} {path}: upstream {e}");
            return reply(&mut conn, "502 Bad Gateway", "text/plain", b"upstream unavailable");
        }
    };
    let split = all.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(all.len());
    let (head, rbody) = all.split_at(split);
    let head = String::from_utf8_lossy(head).to_string();
    let lower = path.to_ascii_lowercase();
    let mut out_body = rbody.to_vec();
    let mut injected = false;
    if lower.contains("loginxml.asp") && !lower.contains("token=") {
        let base = format!("http://{}:{}", relay::local_ip_for("10.0.0.1").unwrap_or_else(|| "10.0.0.53".into()), app.relay.port());
        let (count, items) = portal_items(app, &base);
        // vTuner menus are ISO-8859-1; each byte maps to one char and back.
        let text: String = rbody.iter().map(|&b| b as char).collect();
        if let Some(t) = inject(&text, count, &items) {
            out_body = t.chars().map(|c| c as u32 as u8).collect();
            injected = true;
        }
    }
    let mut out = String::new();
    for (i, line) in head.split("\r\n").enumerate() {
        let l = line.to_ascii_lowercase();
        if line.is_empty() || (i > 0 && (l.starts_with("content-length:") || l.starts_with("transfer-encoding:") || l.starts_with("connection:"))) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", out_body.len()));
    eprintln!("portal {method} {path} -> {}{}", head.lines().next().unwrap_or(""), if injected { " +presets" } else { "" });
    let _ = conn.write_all(out.as_bytes());
    let _ = conn.write_all(&out_body);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
    let port: u16 = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8091);
    // A fixed relay port keeps preset addresses (/slot/N) valid across restarts.
    let relay = RelayServer::start(8093).or_else(|_| RelayServer::start(0)).unwrap_or_else(|e| {
        eprintln!("relay: {e}");
        std::process::exit(1)
    });
    let listener = TcpListener::bind(("0.0.0.0", port)).unwrap_or_else(|e| {
        eprintln!("port {port}: {e}");
        std::process::exit(1)
    });
    eprintln!("radio-server: {} on port {port}, relay on port {}", root.display(), relay.port());
    let store = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".config/radio-server/devices.json");
    let known: Vec<Device> = std::fs::read(&store).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    eprintln!("known devices: {}", known.len());
    // Equalizer: our own file, or the one the earlier Radyo Kumandasi app saved.
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let eq: Equalizer = std::fs::read(store.with_file_name("eq.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .or_else(|| {
            let v: Value = serde_json::from_slice(&std::fs::read(home.join("radyo/stations.json")).ok()?).ok()?;
            serde_json::from_value(v.get("eq")?.clone()).ok()
        })
        .unwrap_or_default();
    eprintln!("equalizer: {eq:?}, ffmpeg: {}", relay::ffmpeg_available());
    let app = Arc::new(App {
        root,
        relay,
        devices: Mutex::new(known),
        store,
        status: Mutex::new(HashMap::new()),
        op: Mutex::new(()),
        eq: Mutex::new(eq),
        last: Mutex::new(HashMap::new()),
        presets: Mutex::new(Vec::new()),
    });
    let presets: Vec<Value> = std::fs::read(app.store.with_file_name("presets.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    eprintln!("presets: {}", presets.len());
    *app.presets.lock().unwrap_or_else(|e| e.into_inner()) = presets;
    app.apply_slots();
    let portal_port: u16 = std::env::var("RADIO_PORTAL_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8092);
    match TcpListener::bind(("0.0.0.0", portal_port)) {
        Ok(l) => {
            let app2 = app.clone();
            std::thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let a = app2.clone();
                    std::thread::spawn(move || portal(&a, c));
                }
            });
            eprintln!("internet radio portal on port {portal_port}");
        }
        Err(e) => eprintln!("portal port {portal_port}: {e}"),
    }
    for conn in listener.incoming().flatten() {
        let app = app.clone();
        std::thread::spawn(move || handle(&app, conn));
    }
}
