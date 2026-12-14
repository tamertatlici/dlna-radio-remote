//! Radyo Kumandasi / DLNA Radio Remote
//!
//! Plays any internet radio stream on an old DLNA/UPnP receiver (e.g. Pioneer VSX).
//! The stream is decoded with ffmpeg and handed to the receiver as lossless FLAC
//! (or WAV / MP3 320), with an optional 3-band equalizer.
//! Serves a mobile web page to pick, add (search radio-browser.info) and remove stations.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const INDEX_HTML: &str = include_str!("index.html");
const ICON_SVG: &str = include_str!("icon.svg");
const MANIFEST: &str = r##"{"name":"Radio Remote","short_name":"Radio","start_url":"/","display":"standalone","background_color":"#111111","theme_color":"#111111","icons":[{"src":"/icon.svg","sizes":"any","type":"image/svg+xml"}]}"##;
const PROTOCOLS: &str = "http,https,tcp,tls,crypto";
/// Most simultaneous streams served (the receiver normally uses one).
const MAX_STREAMS: usize = 4;
/// How long a receiver status answer is reused, so open pages do not flood its control port.
const AMP_CACHE: Duration = Duration::from_secs(2);

/// Highest-quality public streams found for each default station (name, url, sample rate, logo).
const DEFAULT_STATIONS: [(&str, &str, u32, &str); 7] = [
    (
        "Joy FM",
        "http://playerservices.streamtheworld.com/api/livestream-redirect/JOY_FM128AAC.aac",
        44100,
        "https://mediacdns.karnaval.com/stationsites/joyfm/assets/styles/images/apple_touch-icon.png",
    ),
    (
        "Radyo Fenomen",
        "https://live.radyofenomen.com/fenomen/256/chunks.m3u8",
        48000,
        "https://cdn.radyofenomen.com/artwork/logo20.png",
    ),
    ("Radyo Voyage", "https://dygedge.radyotvonline.net/radyovoyage/playlist.m3u8", 44100, "https://radyovoyage.com/vyg-logo.png"),
    (
        "Power FM",
        "https://live.powerapp.com.tr/powerfmadver/256/playlist.m3u8",
        44100,
        "https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_37.png?v=10",
    ),
    (
        "Power Smooth Jazz",
        "https://listen.powerapp.com.tr/powersmoothjazz/256/chunks.m3u8",
        44100,
        "https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_47.png?v=10",
    ),
    (
        "Power Smooth",
        "https://listen.powerapp.com.tr/powersmooth/256/chunks.m3u8",
        44100,
        "https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_2634.png?v=10",
    ),
    (
        "Power Pop",
        "https://listen.powerapp.com.tr/powerpop/256/chunks.m3u8",
        44100,
        "https://cdn.powergroup.com.tr/image/500x500/powerapp/channels/v3/logo_624.png?v=10",
    ),
];

// ---------------------------------------------------------------- data

#[derive(Serialize, Deserialize, Clone)]
struct Station {
    id: u32,
    name: String,
    url: String,
    /// Source sample rate; 44100 and 48000 are passed through untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate: Option<u32>,
    /// Where the logo was downloaded from; the image itself is cached in the logos folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logo: Option<String>,
}

/// 3-band equalizer in dB (-12..12).
#[derive(Serialize, Deserialize, Clone, Copy, Default)]
struct Eq {
    bass: i32,
    mid: i32,
    treble: i32,
}

impl Eq {
    fn clamped(self) -> Eq {
        Eq { bass: self.bass.clamp(-12, 12), mid: self.mid.clamp(-12, 12), treble: self.treble.clamp(-12, 12) }
    }
    /// ffmpeg filter chain. The level is lowered first by the largest boost so nothing clips.
    fn filter(self) -> Option<String> {
        if self.bass == 0 && self.mid == 0 && self.treble == 0 {
            return None;
        }
        let headroom = [self.bass, self.mid, self.treble, 0].into_iter().max().unwrap_or(0);
        Some(format!(
            "volume=-{headroom}dB,bass=g={}:f=100:w=0.7,equalizer=f=1000:t=o:w=1.5:g={},treble=g={}:f=8000:w=0.7",
            self.bass, self.mid, self.treble
        ))
    }
}

#[derive(Serialize, Deserialize)]
struct Store {
    next_id: u32,
    stations: Vec<Station>,
    #[serde(default)]
    eq: Eq,
    /// Station that was playing, used to resume after a restart.
    #[serde(default)]
    last_id: Option<u32>,
}

impl Store {
    fn defaults() -> Self {
        let stations: Vec<Station> = DEFAULT_STATIONS
            .iter()
            .enumerate()
            .map(|(i, (n, u, r, l))| Station {
                id: i as u32 + 1,
                name: n.to_string(),
                url: u.to_string(),
                rate: Some(*r),
                logo: Some(l.to_string()),
            })
            .collect();
        Store { next_id: stations.len() as u32 + 1, stations, eq: Eq::default(), last_id: None }
    }
}

/// Format sent to the receiver. FLAC is lossless, so the stream is not compressed a second time.
#[derive(Clone, Copy, PartialEq)]
enum Fmt {
    Flac,
    Wav,
    Mp3,
}

impl Fmt {
    fn from_env() -> Fmt {
        match env::var("RADYO_FORMAT").unwrap_or_default().to_lowercase().as_str() {
            "mp3" => Fmt::Mp3,
            "wav" => Fmt::Wav,
            _ => Fmt::Flac,
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Fmt::Flac => "flac",
            Fmt::Wav => "wav",
            Fmt::Mp3 => "mp3",
        }
    }
    fn mime(self) -> &'static str {
        match self {
            Fmt::Flac => "audio/x-flac",
            Fmt::Wav => "audio/wav",
            Fmt::Mp3 => "audio/mpeg",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Fmt::Flac => "FLAC lossless",
            Fmt::Wav => "WAV lossless",
            Fmt::Mp3 => "MP3 320 kbps",
        }
    }
    fn codec_args(self) -> &'static [&'static str] {
        match self {
            Fmt::Flac => &["-c:a", "flac", "-compression_level", "0", "-sample_fmt", "s16", "-f", "flac"],
            Fmt::Wav => &["-c:a", "pcm_s16le", "-f", "wav"],
            Fmt::Mp3 => &["-c:a", "libmp3lame", "-b:a", "320k", "-f", "mp3"],
        }
    }
}

struct App {
    store: Mutex<Store>,
    playing: Mutex<Option<u32>>,
    op: Mutex<()>,
    data_path: PathBuf,
    logo_dir: PathBuf,
    amp_host: String,
    port: u16,
    fmt: Fmt,
    nonce: AtomicU64,
    amp_cache: Mutex<Option<(Instant, AmpStatus)>>,
    /// Consecutive stream failures, used for the retry back-off.
    fails: AtomicU32,
    streams: AtomicUsize,
}

impl App {
    fn save(&self) {
        let text = match serde_json::to_string_pretty(&*self.store.lock().unwrap()) {
            Ok(t) => t,
            Err(_) => return,
        };
        let tmp = self.data_path.with_extension("json.tmp");
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, &self.data_path);
        }
    }
    fn station(&self, id: u32) -> Option<Station> {
        self.store.lock().unwrap().stations.iter().find(|s| s.id == id).cloned()
    }
    fn stations(&self) -> Vec<Station> {
        self.store.lock().unwrap().stations.clone()
    }
    fn eq(&self) -> Eq {
        self.store.lock().unwrap().eq
    }
    fn logo_path(&self, id: u32) -> PathBuf {
        self.logo_dir.join(id.to_string())
    }
    /// Modification time of the cached logo, used to bust browser caches when it changes.
    fn logo_version(&self, id: u32) -> Option<u64> {
        let modified = fs::metadata(self.logo_path(id)).ok()?.modified().ok()?;
        modified.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
    }
    fn set_last(&self, id: Option<u32>) {
        let changed = {
            let mut store = self.store.lock().unwrap();
            let changed = store.last_id != id;
            store.last_id = id;
            changed
        };
        if changed {
            self.save();
        }
    }
}

// ---------------------------------------------------------------- HTTP helpers

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut content_length = 0usize;
    for _ in 0..100 {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; content_length.min(64 * 1024)];
    reader.read_exact(&mut body).ok()?;
    let (path, qs) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };
    Some(Request { method, path, query: parse_query(&qs), body })
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    qs.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if b[i] == b'%' && i + 2 < b.len() {
            match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(v) => {
                    out.push(v);
                    i += 3;
                }
                None => {
                    out.push(b'%');
                    i += 1;
                }
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect()
}

fn respond(s: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
    let _ = s.flush();
}

fn json_resp(s: &mut TcpStream, code: u16, v: &Value) {
    respond(s, code, "application/json; charset=utf-8", v.to_string().as_bytes());
}

fn json_err(s: &mut TcpStream, code: u16, msg: &str) {
    json_resp(s, code, &json!({ "error": msg }));
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn ascii_only(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            'ç' => Some('c'),
            'Ç' => Some('C'),
            'ğ' => Some('g'),
            'Ğ' => Some('G'),
            'ı' => Some('i'),
            'İ' => Some('I'),
            'ö' => Some('o'),
            'Ö' => Some('O'),
            'ş' => Some('s'),
            'Ş' => Some('S'),
            'ü' => Some('u'),
            'Ü' => Some('U'),
            c if c.is_ascii() && !c.is_ascii_control() => Some(c),
            _ => None,
        })
        .collect()
}

fn connect(host: &str, port: u16, secs: u64) -> Option<TcpStream> {
    let addr = (host, port).to_socket_addrs().ok()?.next()?;
    TcpStream::connect_timeout(&addr, Duration::from_secs(secs)).ok()
}

// ---------------------------------------------------------------- receiver control

/// Pioneer IP control (port 8102). Silently ignored on receivers without it.
fn amp_send(host: &str, cmds: &[&str]) {
    if let Some(mut s) = connect(host, 8102, 3) {
        for c in cmds {
            let _ = s.write_all(format!("{c}\r\n").as_bytes());
            thread::sleep(Duration::from_millis(350));
        }
    }
}

#[derive(Clone)]
struct AmpStatus {
    power_on: Option<bool>,
    input: Option<String>,
    vol_db: Option<f32>,
}

fn has_line(data: &[u8], prefix: &str) -> bool {
    String::from_utf8_lossy(data).split(['\r', '\n']).any(|l| l.trim().starts_with(prefix))
}

fn amp_status(host: &str) -> AmpStatus {
    let mut st = AmpStatus { power_on: None, input: None, vol_db: None };
    let mut s = match connect(host, 8102, 2) {
        Some(s) => s,
        None => return st,
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    for (q, expect) in [("?P\r\n", "PWR"), ("?F\r\n", "FN"), ("?V\r\n", "VOL")] {
        let _ = s.write_all(q.as_bytes());
        let until = Instant::now() + Duration::from_millis(900);
        while Instant::now() < until {
            if let Ok(n) = s.read(&mut buf) {
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if has_line(&data, expect) {
                    break;
                }
            }
        }
    }
    for line in String::from_utf8_lossy(&data).split(['\r', '\n']) {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("PWR") {
            st.power_on = Some(v == "0");
        } else if let Some(v) = line.strip_prefix("FN") {
            st.input = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("VOL") {
            if let Ok(n) = v.parse::<i32>() {
                st.vol_db = Some((n - 161) as f32 / 2.0);
            }
        }
    }
    st
}

fn amp_status_cached(app: &App) -> AmpStatus {
    let mut cache = app.amp_cache.lock().unwrap();
    if let Some((t, st)) = cache.as_ref() {
        if t.elapsed() < AMP_CACHE {
            return st.clone();
        }
    }
    let st = amp_status(&app.amp_host);
    *cache = Some((Instant::now(), st.clone()));
    st
}

fn forget_amp_status(app: &App) {
    *app.amp_cache.lock().unwrap() = None;
}

/// UPnP AVTransport SOAP call. Returns true on HTTP 200.
fn upnp(host: &str, port: u16, action: &str, args: &str) -> bool {
    let body = format!(
        r##"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="urn:schemas-upnp-org:service:AVTransport:1">{args}</u:{action}></s:Body></s:Envelope>"##
    );
    let mut s = match connect(host, port, 4) {
        Some(s) => s,
        None => return false,
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let req = format!(
        "POST /AVTransport/ctrl HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPACTION: \"urn:schemas-upnp-org:service:AVTransport:1#{action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 256];
    match s.read(&mut buf) {
        Ok(n) if n > 12 => {
            let head = String::from_utf8_lossy(&buf[..n]);
            head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
        }
        _ => false,
    }
}

fn upnp_port() -> u16 {
    env::var("AMP_UPNP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8080)
}

fn local_ip_towards(host: &str) -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect((host, 9))?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}

fn play(app: &App, id: u32) -> Result<String, String> {
    let _guard = app.op.lock().unwrap();
    let st = app.station(id).ok_or("Station not found")?;
    // A fresh query value makes the receiver open a new connection even for the same station.
    let n = app.nonce.fetch_add(1, Ordering::Relaxed);
    let url = format!("http://{}:{}/s/{}.{}?v={}", local_ip_towards(&app.amp_host), app.port, id, app.fmt.ext(), n);
    let art = match app.logo_version(id) {
        Some(_) => format!(
            "<upnp:albumArtURI>{}</upnp:albumArtURI>",
            xml_escape(&format!("http://{}:{}/logo/{}", local_ip_towards(&app.amp_host), app.port, id))
        ),
        None => String::new(),
    };
    let didl = format!(
        r##"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="1" parentID="0" restricted="1"><dc:title>{}</dc:title><upnp:class>object.item.audioItem.audioBroadcast</upnp:class>{}<res protocolInfo="http-get:*:{}:*">{}</res></item></DIDL-Lite>"##,
        xml_escape(&st.name),
        art,
        app.fmt.mime(),
        xml_escape(&url)
    );
    amp_send(&app.amp_host, &["PO"]);
    let args = format!(
        "<InstanceID>0</InstanceID><CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        xml_escape(&url),
        xml_escape(&didl)
    );
    let port = upnp_port();
    let mut ok = false;
    for _ in 0..10 {
        if upnp(&app.amp_host, port, "SetAVTransportURI", &args) {
            ok = true;
            break;
        }
        thread::sleep(Duration::from_secs(2));
    }
    if !ok {
        return Err("Could not reach the receiver".into());
    }
    upnp(&app.amp_host, port, "Play", "<InstanceID>0</InstanceID><Speed>1</Speed>");
    *app.playing.lock().unwrap() = Some(id);
    app.set_last(Some(id));
    forget_amp_status(app);
    Ok(st.name)
}

fn stop(app: &App) {
    let _guard = app.op.lock().unwrap();
    upnp(&app.amp_host, upnp_port(), "Stop", "<InstanceID>0</InstanceID>");
    *app.playing.lock().unwrap() = None;
    app.set_last(None);
    forget_amp_status(app);
}

fn status_json(app: &App) -> Value {
    let amp = amp_status_cached(app);
    let mut id = *app.playing.lock().unwrap();
    let switched_away = amp.input.as_deref().map_or(false, |i| i != "47");
    if id.is_some() && (amp.power_on == Some(false) || switched_away) {
        *app.playing.lock().unwrap() = None;
        id = None;
        if switched_away {
            // The listener chose another source on the receiver: do not resume after a restart.
            app.set_last(None);
        }
    }
    let name = id.and_then(|i| app.station(i)).map(|s| s.name);
    json!({
        "playing": name.is_some(),
        "id": id,
        "station": name,
        "power": amp.power_on,
        "volume_db": amp.vol_db,
        "format": app.fmt.label(),
        "v": VERSION,
    })
}

// ---------------------------------------------------------------- logos

fn image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if data.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF8") {
        Some("image/gif")
    } else if data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.starts_with(&[0, 0, 1, 0]) {
        Some("image/x-icon")
    } else if String::from_utf8_lossy(&data[..data.len().min(512)]).to_lowercase().contains("<svg") {
        Some("image/svg+xml")
    } else {
        None
    }
}

/// Downloads a logo into the cache and keeps it only if it really is an image.
fn fetch_logo(app: &App, id: u32, url: &str) -> bool {
    if !valid_url(url) {
        return false;
    }
    let tmp = app.logo_dir.join(format!("{id}.download"));
    let ok = Command::new("curl")
        .args(["-sL", "-m", "20", "--max-filesize", "3000000", "-A", "Mozilla/5.0 (radio-remote)", "-o"])
        .arg(&tmp)
        .arg(url)
        .stdin(Stdio::null())
        .status()
        .map(|st| st.success())
        .unwrap_or(false);
    if ok && fs::read(&tmp).ok().map_or(false, |d| image_type(&d).is_some()) {
        return fs::rename(&tmp, app.logo_path(id)).is_ok();
    }
    let _ = fs::remove_file(&tmp);
    false
}

/// Finds a station's logo on radio-browser.info by its stream address.
fn lookup_favicon(stream_url: &str) -> Option<String> {
    let url = format!("https://de1.api.radio-browser.info/json/stations/byurl?url={}", percent_encode(stream_url));
    let out = Command::new("curl").args(["-s", "-m", "12", "-A", "radio-remote/0.4", &url]).output().ok()?;
    let list: Value = serde_json::from_slice(&out.stdout).ok()?;
    list.as_array()?
        .iter()
        .filter_map(|s| s["favicon"].as_str())
        .map(|f| f.trim().to_string())
        .find(|f| valid_url(f))
}

fn serve_logo(app: &App, s: &mut TcpStream, id: u32) {
    let data = match fs::read(app.logo_path(id)) {
        Ok(d) => d,
        Err(_) => return respond(s, 404, "text/plain", b"not found"),
    };
    let Some(kind) = image_type(&data) else {
        return respond(s, 404, "text/plain", b"not found");
    };
    // Logos come from other sites: never let one run scripts on this origin.
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: public, max-age=604800\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nConnection: close\r\n\r\n",
        data.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(&data);
}

fn set_logo(app: &App, s: &mut TcpStream, id: u32, body: &[u8]) {
    #[derive(Deserialize)]
    struct LogoReq {
        url: String,
    }
    let req: LogoReq = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => return json_err(s, 400, "Invalid request"),
    };
    let url = req.url.trim().to_string();
    if app.station(id).is_none() {
        return json_err(s, 404, "Station not found");
    }
    if !fetch_logo(app, id, &url) {
        return json_err(s, 400, "Could not load an image from that address");
    }
    if let Some(st) = app.store.lock().unwrap().stations.iter_mut().find(|x| x.id == id) {
        st.logo = Some(url);
    }
    app.save();
    json_resp(s, 200, &stations_json(app));
}

fn stations_json(app: &App) -> Value {
    let list: Vec<Value> = app
        .stations()
        .into_iter()
        .map(|st| {
            let logo = app.logo_version(st.id).map(|v| format!("/logo/{}?v={}", st.id, v));
            json!({ "id": st.id, "name": st.name, "url": st.url, "logo": logo })
        })
        .collect();
    json!(list)
}

// ---------------------------------------------------------------- stations and equalizer

fn valid_url(u: &str) -> bool {
    (u.starts_with("http://") || u.starts_with("https://")) && u.len() < 2000 && !u.chars().any(char::is_whitespace)
}

/// Checks that the URL carries audio and returns its sample rate.
fn probe_audio(url: &str) -> Option<u32> {
    let out = Command::new("timeout")
        .args([
            "15", "ffprobe", "-v", "error", "-protocol_whitelist", PROTOCOLS, "-select_streams", "a", "-show_entries",
            "stream=codec_type,sample_rate", "-of", "csv=p=0", url,
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("audio,"))
        .filter_map(|r| r.trim().parse::<u32>().ok())
        .next()
}

#[derive(Deserialize)]
struct NewStation {
    name: String,
    url: String,
    #[serde(default)]
    logo: Option<String>,
}

fn add_station(app: &App, s: &mut TcpStream, body: &[u8]) {
    let ns: NewStation = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => return json_err(s, 400, "Invalid request"),
    };
    let name: String = ns.name.trim().chars().take(60).collect();
    let url = ns.url.trim().to_string();
    if name.is_empty() {
        return json_err(s, 400, "Station name cannot be empty");
    }
    if !valid_url(&url) {
        return json_err(s, 400, "Stream URL must start with http:// or https://");
    }
    if app.stations().iter().any(|x| x.url == url) {
        return json_err(s, 400, "This station is already in the list");
    }
    let rate = match probe_audio(&url) {
        Some(r) => r,
        None => return json_err(s, 400, "No audio found at this address, please check it"),
    };
    let st = {
        let mut store = app.store.lock().unwrap();
        let st = Station { id: store.next_id, name, url, rate: Some(rate), logo: None };
        store.next_id += 1;
        store.stations.push(st.clone());
        st
    };
    // Use the logo that came with the station; if it is missing or broken, ask radio-browser.info.
    let provided = ns.logo.as_deref().map(str::trim).filter(|l| valid_url(l)).map(String::from);
    let mut logo = provided.clone().filter(|l| fetch_logo(app, st.id, l));
    if logo.is_none() {
        logo = lookup_favicon(&st.url).filter(|f| Some(f) != provided.as_ref() && fetch_logo(app, st.id, f));
    }
    if let Some(l) = logo {
        if let Some(x) = app.store.lock().unwrap().stations.iter_mut().find(|x| x.id == st.id) {
            x.logo = Some(l);
        }
    }
    app.save();
    json_resp(s, 200, &json!({ "id": st.id, "name": st.name }));
}

fn delete_station(app: &App, s: &mut TcpStream, id: u32) {
    let removed = {
        let mut store = app.store.lock().unwrap();
        let before = store.stations.len();
        store.stations.retain(|x| x.id != id);
        before != store.stations.len()
    };
    if !removed {
        return json_err(s, 404, "Station not found");
    }
    let _ = fs::remove_file(app.logo_path(id));
    app.save();
    json_resp(s, 200, &json!({ "ok": true }));
}

fn set_eq(app: &App, s: &mut TcpStream, body: &[u8]) {
    let eq = match serde_json::from_slice::<Eq>(body) {
        Ok(v) => v.clamped(),
        Err(_) => return json_err(s, 400, "Invalid equalizer value"),
    };
    app.store.lock().unwrap().eq = eq;
    app.save();
    // The filter is fixed when ffmpeg starts, so restart the current station to apply it.
    let current = *app.playing.lock().unwrap();
    if let Some(id) = current {
        let _ = play(app, id);
    }
    json_resp(s, 200, &json!(eq));
}

fn search(q: &str, country: Option<&str>) -> Vec<Value> {
    let mut extra = String::new();
    if let Some(c) = country {
        extra = format!("&countrycode={}", percent_encode(c));
    }
    for host in ["de1", "nl1", "at1"] {
        let url = format!(
            "https://{host}.api.radio-browser.info/json/stations/search?name={}{extra}&hidebroken=true&order=bitrate&reverse=true&limit=25",
            percent_encode(q)
        );
        let out = match Command::new("curl").args(["-s", "-m", "12", "-A", "radio-remote/0.4", &url]).output() {
            Ok(o) => o,
            Err(_) => continue,
        };
        if let Ok(Value::Array(arr)) = serde_json::from_slice::<Value>(&out.stdout) {
            let mut seen = HashSet::new();
            return arr
                .iter()
                .filter_map(|s| {
                    let url = s["url_resolved"].as_str().filter(|u| !u.is_empty()).or(s["url"].as_str())?.to_string();
                    if !valid_url(&url) || !seen.insert(url.clone()) {
                        return None;
                    }
                    Some(json!({
                        "name": s["name"].as_str().unwrap_or("").trim(),
                        "url": url,
                        "codec": s["codec"],
                        "bitrate": s["bitrate"],
                        "country": s["countrycode"],
                        "favicon": s["favicon"].as_str().map(str::trim).filter(|f| valid_url(f)),
                    }))
                })
                .collect();
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------- streaming

/// Decrements the active-stream counter when a stream ends, whatever the path.
struct StreamSlot<'a>(&'a AtomicUsize);

impl Drop for StreamSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The source stream ended on its own: restart the same station with a growing pause,
/// unless the listener stopped it, switched source or turned the receiver off.
fn schedule_recovery(app: Arc<App>, id: u32, ran: Duration) {
    let fails = if ran >= Duration::from_secs(60) {
        app.fails.store(1, Ordering::SeqCst);
        1
    } else {
        app.fails.fetch_add(1, Ordering::SeqCst) + 1
    };
    if fails > 6 {
        eprintln!("Stream keeps failing, giving up");
        app.fails.store(0, Ordering::SeqCst);
        let mut playing = app.playing.lock().unwrap();
        if *playing == Some(id) {
            *playing = None;
        }
        return;
    }
    let delay = Duration::from_secs((3u64 << (fails - 1)).min(120));
    thread::spawn(move || {
        thread::sleep(delay);
        if *app.playing.lock().unwrap() != Some(id) {
            return;
        }
        forget_amp_status(&app);
        let amp = amp_status_cached(&app);
        if amp.power_on == Some(false) || amp.input.as_deref().map_or(false, |i| i != "47") {
            return;
        }
        eprintln!("Restarting stream (attempt {fails})");
        let _ = play(&app, id);
    });
}

fn serve_stream(app: Arc<App>, mut s: TcpStream, id: u32, head_only: bool) {
    let st = match app.station(id) {
        Some(x) => x,
        None => return respond(&mut s, 404, "text/plain", b"not found"),
    };
    if head_only {
        let head = format!("HTTP/1.0 200 OK\r\nContent-Type: {}\r\nConnection: close\r\n\r\n", app.fmt.mime());
        let _ = s.write_all(head.as_bytes());
        return;
    }
    if app.streams.fetch_add(1, Ordering::SeqCst) >= MAX_STREAMS {
        app.streams.fetch_sub(1, Ordering::SeqCst);
        return respond(&mut s, 503, "text/plain", b"too many streams");
    }
    let _slot = StreamSlot(&app.streams);
    let head = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {}\r\nCache-Control: no-cache\r\nicy-name: {}\r\nConnection: close\r\n\r\n",
        app.fmt.mime(),
        ascii_only(&st.name)
    );
    if s.write_all(head.as_bytes()).is_err() {
        return;
    }
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    // rw_timeout turns a silent stall into an error, so a frozen source is restarted instead of hanging.
    let mut args: Vec<String> = [
        "-nostdin", "-loglevel", "error", "-protocol_whitelist", PROTOCOLS, "-rw_timeout", "15000000", "-reconnect", "1",
        "-reconnect_streamed", "1", "-reconnect_delay_max", "10",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    if !st.url.contains(".m3u8") {
        // Plain Icecast/Shoutcast streams: reconnect when the server ends the stream.
        args.extend(["-reconnect_at_eof", "1"].iter().map(|a| a.to_string()));
    }
    args.extend(["-i", st.url.as_str(), "-vn", "-ac", "2"].iter().map(|a| a.to_string()));
    if let Some(f) = app.eq().filter() {
        args.push("-af".into());
        args.push(f);
    }
    // Keep the source sample rate when the receiver supports it, otherwise resample once.
    if !matches!(st.rate, Some(44100) | Some(48000)) {
        args.push("-ar".into());
        args.push("44100".into());
    }
    args.extend(app.fmt.codec_args().iter().map(|a| a.to_string()));
    args.push("pipe:1".into());
    let child = Command::new("ffmpeg").args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(_) => return,
    };
    let started = Instant::now();
    let mut source_ended = false;
    if let Some(mut out) = child.stdout.take() {
        let mut buf = [0u8; 16384];
        loop {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => {
                    source_ended = true;
                    break;
                }
                Ok(n) => {
                    // A write error means the receiver closed the stream (stop, other station, power off).
                    if s.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if source_ended {
        eprintln!("{} stream ended after {} s", st.name, started.elapsed().as_secs());
        drop(s);
        schedule_recovery(app.clone(), id, started.elapsed());
    }
}

// ---------------------------------------------------------------- routing

fn vol(app: &App, up: bool) {
    amp_send(&app.amp_host, if up { &["VU", "VU", "VU", "VU"] } else { &["VD", "VD", "VD", "VD"] });
    forget_amp_status(app);
}

fn handle(app: Arc<App>, mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let peer = s.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    // Browsers that try HTTPS first (e.g. Safari) would wait on a plain-HTTP server; close at once so they fall back.
    let mut first = [0u8; 1];
    if matches!(s.peek(&mut first), Ok(1)) && first[0] == 0x16 {
        eprintln!("{peer} HTTPS attempt closed (browser will fall back to HTTP)");
        return;
    }
    let req = match read_request(&s) {
        Some(r) => r,
        None => {
            eprintln!("{peer} could not read request");
            return;
        }
    };
    let m = req.method.as_str();
    let p = req.path.as_str();
    if !p.ends_with("status") {
        eprintln!("{peer} {m} {p}");
    }

    if let Some(rest) = p.strip_prefix("/s/") {
        return match (m, rest.split('.').next().and_then(|x| x.parse::<u32>().ok())) {
            ("GET", Some(id)) => serve_stream(app, s, id, false),
            ("HEAD", Some(id)) => serve_stream(app, s, id, true),
            _ => respond(&mut s, 404, "text/plain", b"not found"),
        };
    }
    if let Some(rest) = p.strip_prefix("/logo/") {
        return match (m, rest.parse::<u32>().ok()) {
            ("GET", Some(id)) => serve_logo(&app, &mut s, id),
            _ => respond(&mut s, 404, "text/plain", b"not found"),
        };
    }
    match (m, p) {
        ("GET", "/") | ("GET", "/index.html") => {
            respond(&mut s, 200, "text/html; charset=utf-8", INDEX_HTML.replace("__VERSION__", VERSION).as_bytes())
        }
        ("GET", "/icon.svg") => respond(&mut s, 200, "image/svg+xml", ICON_SVG.as_bytes()),
        ("GET", "/manifest.webmanifest") => respond(&mut s, 200, "application/manifest+json", MANIFEST.as_bytes()),
        ("GET", "/api/stations") => json_resp(&mut s, 200, &stations_json(&app)),
        ("GET", "/api/status") => json_resp(&mut s, 200, &status_json(&app)),
        ("GET", "/api/eq") => json_resp(&mut s, 200, &json!(app.eq())),
        ("POST", "/api/eq") => set_eq(&app, &mut s, &req.body),
        ("GET", "/api/search") => {
            let q = req.query.get("q").map(|v| v.trim().to_string()).unwrap_or_default();
            if q.chars().count() < 2 {
                return json_err(&mut s, 400, "Type at least 2 letters");
            }
            let country = req.query.get("country").map(|c| c.trim()).filter(|c| c.len() == 2);
            json_resp(&mut s, 200, &json!(search(&q, country)));
        }
        ("POST", "/api/stations") => add_station(&app, &mut s, &req.body),
        ("POST", "/api/stop") => {
            stop(&app);
            json_resp(&mut s, 200, &json!({ "ok": true }));
        }
        ("POST", "/api/vol/up") => {
            vol(&app, true);
            json_resp(&mut s, 200, &json!({ "ok": true }));
        }
        ("POST", "/api/vol/down") => {
            vol(&app, false);
            json_resp(&mut s, 200, &json!({ "ok": true }));
        }
        // Routes of the first page version, kept so an old copy saved on a home screen still works.
        ("POST", "/play") => {
            let idx = req.query.get("i").and_then(|v| v.parse::<usize>().ok());
            if let Some(id) = idx.and_then(|i| app.stations().get(i).map(|st| st.id)) {
                let _ = play(&app, id);
            }
            json_resp(&mut s, 200, &status_json(&app));
        }
        ("POST", "/stop") => {
            stop(&app);
            json_resp(&mut s, 200, &status_json(&app));
        }
        ("POST", "/vol") => {
            vol(&app, req.query.get("d").map(|d| d == "up").unwrap_or(true));
            json_resp(&mut s, 200, &status_json(&app));
        }
        ("GET", "/status") => json_resp(&mut s, 200, &status_json(&app)),
        _ => {
            if let Some(id) = p.strip_prefix("/api/play/").and_then(|x| x.parse::<u32>().ok()) {
                if m != "POST" {
                    return json_err(&mut s, 405, "Method not allowed");
                }
                return match play(&app, id) {
                    Ok(name) => json_resp(&mut s, 200, &json!({ "ok": true, "station": name })),
                    Err(e) => json_err(&mut s, 502, &e),
                };
            }
            if let Some(rest) = p.strip_prefix("/api/stations/") {
                let mut parts = rest.split('/');
                let id = parts.next().and_then(|x| x.parse::<u32>().ok());
                return match (m, id, parts.next()) {
                    ("DELETE", Some(id), None) => delete_station(&app, &mut s, id),
                    ("POST", Some(id), Some("logo")) => set_logo(&app, &mut s, id, &req.body),
                    _ => json_err(&mut s, 405, "Method not allowed"),
                };
            }
            respond(&mut s, 404, "text/plain; charset=utf-8", b"Not found");
        }
    }
}

fn main() {
    let amp_host = match env::var("AMP_HOST") {
        Ok(h) if !h.trim().is_empty() => h.trim().to_string(),
        _ => {
            eprintln!("AMP_HOST is required (the receiver's IP address), e.g. AMP_HOST=192.168.1.50");
            std::process::exit(2);
        }
    };
    let port: u16 = env::var("RADYO_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8090);
    let data_path = env::var("RADYO_DATA").map(PathBuf::from).unwrap_or_else(|_| {
        let home = env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config").join("radyo-kumandasi").join("stations.json")
    });
    if let Some(dir) = data_path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let logo_dir = data_path.parent().map(|d| d.join("logos")).unwrap_or_else(|| PathBuf::from("logos"));
    let _ = fs::create_dir_all(&logo_dir);
    let store = fs::read_to_string(&data_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Store>(&t).ok())
        .unwrap_or_else(Store::defaults);
    let app = Arc::new(App {
        store: Mutex::new(store),
        playing: Mutex::new(None),
        op: Mutex::new(()),
        data_path,
        logo_dir,
        amp_host,
        port,
        fmt: Fmt::from_env(),
        nonce: AtomicU64::new(1),
        amp_cache: Mutex::new(None),
        fails: AtomicU32::new(0),
        streams: AtomicUsize::new(0),
    });
    app.save();

    // Download any logo that is not cached yet.
    {
        let app = app.clone();
        thread::spawn(move || {
            for st in app.stations() {
                if app.logo_version(st.id).is_none() {
                    if let Some(l) = st.logo.as_deref() {
                        fetch_logo(&app, st.id, l);
                    }
                }
            }
        });
    }

    // After a restart, continue the last station if the receiver is still on and on its DLNA input.
    {
        let app = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(5));
            let last = app.store.lock().unwrap().last_id;
            if let Some(id) = last {
                let amp = amp_status_cached(&app);
                if amp.power_on == Some(true) && amp.input.as_deref() == Some("47") {
                    eprintln!("Resuming last station");
                    let _ = play(&app, id);
                }
            }
        });
    }

    let listener = TcpListener::bind(("0.0.0.0", port)).unwrap_or_else(|e| {
        eprintln!("Cannot open port {port}: {e}");
        std::process::exit(1);
    });
    eprintln!(
        "Radio Remote {VERSION} running: http://<this-computer-ip>:{port}  (receiver: {}, format: {})",
        app.amp_host,
        app.fmt.label()
    );
    for conn in listener.incoming().flatten() {
        let app = app.clone();
        thread::spawn(move || handle(app, conn));
    }
}
