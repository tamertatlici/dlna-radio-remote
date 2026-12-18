//! Receiver control protocols.
//!
//! * Pioneer legacy (2009-2015 VSX/SC models): text commands on TCP 8102 or 23.
//! * eISCP (Onkyo, Integra and Pioneer from 2016): TCP/UDP 60128.
//! * Denon / Marantz: text commands on TCP 23.
//! * Yamaha MusicCast: HTTP "YamahaExtendedControl" API.

use crate::http;
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    PioneerLegacy,
    Eiscp,
    Denon,
    YamahaYxc,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Protocol::PioneerLegacy => "Pioneer",
            Protocol::Eiscp => "Onkyo / Pioneer (eISCP)",
            Protocol::Denon => "Denon / Marantz",
            Protocol::YamahaYxc => "Yamaha MusicCast",
        }
    }
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Control {
    pub protocol: Protocol,
    pub ip: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Status {
    pub power: Option<bool>,
    pub input: Option<String>,
    pub input_name: Option<String>,
    /// True when the receiver is on a network/streaming input.
    pub network_input: bool,
    pub volume: Option<f32>,
    /// "dB" or "level"
    pub volume_unit: String,
    pub mute: Option<bool>,
}

const CONNECT: Duration = Duration::from_millis(900);
const ANSWER: Duration = Duration::from_millis(900);

fn connect(ip: &str, port: u16) -> Result<TcpStream, String> {
    let addr: SocketAddr = format!("{ip}:{port}").parse().map_err(|e| format!("{ip}: {e}"))?;
    let s = TcpStream::connect_timeout(&addr, CONNECT).map_err(|e| format!("{addr}: {e}"))?;
    s.set_read_timeout(Some(Duration::from_millis(150))).ok();
    s.set_write_timeout(Some(Duration::from_secs(2))).ok();
    s.set_nodelay(true).ok();
    Ok(s)
}

// ---------------------------------------------------------------------------
// Line based protocols (Pioneer legacy, Denon/Marantz)

struct LineSession {
    s: TcpStream,
    buf: Vec<u8>,
}

impl LineSession {
    fn open(ip: &str, port: u16) -> Result<Self, String> {
        Ok(LineSession { s: connect(ip, port)?, buf: Vec::new() })
    }

    fn send(&mut self, cmd: &str) -> Result<(), String> {
        self.s.write_all(format!("{cmd}\r").as_bytes()).map_err(|e| format!("send {cmd}: {e}"))
    }

    fn read_line(&mut self, deadline: Instant) -> Option<String> {
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\r' || b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                let l = String::from_utf8_lossy(&line).trim().to_string();
                if !l.is_empty() {
                    return Some(l);
                }
                continue;
            }
            if Instant::now() >= deadline {
                return None;
            }
            let mut tmp = [0u8; 512];
            match self.s.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(_) => {}
            }
        }
    }

    /// Send `cmd` and return the first answer line that starts with one of `prefixes`.
    fn ask(&mut self, cmd: &str, prefixes: &[&str], wait: Duration) -> Option<String> {
        self.send(cmd).ok()?;
        let deadline = Instant::now() + wait;
        while let Some(l) = self.read_line(deadline) {
            if prefixes.iter().any(|p| l.starts_with(p)) {
                return Some(l);
            }
        }
        None
    }

    fn drain(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        while self.read_line(deadline).is_some() {}
    }
}

fn pioneer_session(ip: &str, port: u16) -> Result<LineSession, String> {
    let mut s = LineSession::open(ip, port)?;
    // Pioneer receivers need a lone CR to wake the command interface.
    s.send("")?;
    std::thread::sleep(Duration::from_millis(120));
    Ok(s)
}

pub fn pioneer_input_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "04" => "DVD",
        "25" => "BD",
        "05" => "TV/SAT",
        "06" => "SAT/CBL",
        "15" => "DVR/BDR",
        "10" => "Video",
        "19" => "HDMI 1",
        "20" => "HDMI 2",
        "21" => "HDMI 3",
        "22" => "HDMI 4",
        "23" => "HDMI 5",
        "24" => "HDMI 6",
        "26" => "Network",
        "38" => "Internet Radio",
        "41" => "Pandora",
        "44" => "Media Server",
        "45" => "Favorites",
        "46" => "AirPlay",
        "47" => "DLNA Renderer",
        "48" => "MHL",
        "53" => "Spotify",
        "17" => "iPod/USB",
        "01" => "CD",
        "02" => "Tuner",
        "33" => "Adapter Port",
        "12" => "Multi Channel In",
        _ => return None,
    })
}

fn pioneer_status(c: &Control) -> Result<Status, String> {
    let mut s = pioneer_session(&c.ip, c.port)?;
    let mut st = Status { volume_unit: "dB".into(), ..Default::default() };
    let power = s.ask("?P", &["PWR"], ANSWER).ok_or("no answer to ?P")?;
    st.power = Some(power == "PWR0");
    if let Some(l) = s.ask("?F", &["FN"], ANSWER) {
        let code = l[2..].to_string();
        st.input_name = pioneer_input_name(&code).map(str::to_string);
        st.network_input = ["26", "38", "41", "44", "45", "46", "47", "53"].contains(&code.as_str());
        st.input = Some(code);
    }
    if let Some(l) = s.ask("?V", &["VOL"], ANSWER) {
        if let Ok(v) = l[3..].parse::<i32>() {
            st.volume = Some((v - 161) as f32 / 2.0);
        }
    }
    if let Some(l) = s.ask("?M", &["MUT"], ANSWER) {
        st.mute = Some(l == "MUT0");
    }
    Ok(st)
}

fn pioneer_cmd(c: &Control, cmd: &str) -> Result<(), String> {
    let mut s = pioneer_session(&c.ip, c.port)?;
    s.send(cmd)?;
    s.drain(Duration::from_millis(300));
    Ok(())
}

fn denon_status(c: &Control) -> Result<Status, String> {
    let mut s = LineSession::open(&c.ip, c.port)?;
    let mut st = Status { volume_unit: "level".into(), ..Default::default() };
    let p = s.ask("PW?", &["PWON", "PWSTANDBY"], ANSWER).ok_or("no answer to PW?")?;
    st.power = Some(p == "PWON");
    if let Some(l) = s.ask("SI?", &["SI"], ANSWER) {
        let src = l[2..].to_string();
        st.network_input = ["NET", "SERVER", "IRADIO", "FAVORITES", "DMP", "BT"].contains(&src.as_str());
        st.input_name = Some(src.clone());
        st.input = Some(src);
    }
    if let Some(l) = s.ask("MV?", &["MV"], ANSWER) {
        let digits: String = l[2..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(v) = digits.parse::<f32>() {
            st.volume = Some(if digits.len() == 3 { v / 10.0 } else { v });
        }
    }
    if let Some(l) = s.ask("MU?", &["MUON", "MUOFF"], ANSWER) {
        st.mute = Some(l == "MUON");
    }
    Ok(st)
}

fn denon_cmd(c: &Control, cmd: &str) -> Result<(), String> {
    let mut s = LineSession::open(&c.ip, c.port)?;
    s.send(cmd)?;
    s.drain(Duration::from_millis(300));
    Ok(())
}

// ---------------------------------------------------------------------------
// eISCP (Onkyo / Integra / Pioneer 2016+)

pub fn eiscp_packet(cmd: &str) -> Vec<u8> {
    let data = format!("!1{cmd}\r");
    let mut p = b"ISCP".to_vec();
    p.extend_from_slice(&16u32.to_be_bytes());
    p.extend_from_slice(&(data.len() as u32).to_be_bytes());
    p.extend_from_slice(&[1, 0, 0, 0]);
    p.extend_from_slice(data.as_bytes());
    p
}

/// Parse all complete eISCP messages in `buf`, returning them and the bytes consumed.
pub fn eiscp_parse(buf: &[u8]) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    let mut i = 0;
    while buf.len() >= i + 16 {
        if &buf[i..i + 4] != b"ISCP" {
            // resync
            match buf[i + 1..].windows(4).position(|w| w == b"ISCP") {
                Some(p) => {
                    i += p + 1;
                    continue;
                }
                None => return (out, buf.len().saturating_sub(3)),
            }
        }
        let hsize = u32::from_be_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]) as usize;
        let dsize = u32::from_be_bytes([buf[i + 8], buf[i + 9], buf[i + 10], buf[i + 11]]) as usize;
        if buf.len() < i + hsize + dsize {
            break;
        }
        let data = &buf[i + hsize..i + hsize + dsize];
        let text = String::from_utf8_lossy(data);
        let msg = text.trim_start_matches('!').trim_end_matches(['\u{1a}', '\r', '\n', '\0']);
        let msg = msg.strip_prefix('1').unwrap_or(msg);
        out.push(msg.to_string());
        i += hsize + dsize;
    }
    (out, i)
}

struct EiscpSession {
    s: TcpStream,
    buf: Vec<u8>,
}

impl EiscpSession {
    fn open(ip: &str, port: u16) -> Result<Self, String> {
        Ok(EiscpSession { s: connect(ip, port)?, buf: Vec::new() })
    }

    fn send(&mut self, cmd: &str) -> Result<(), String> {
        self.s.write_all(&eiscp_packet(cmd)).map_err(|e| format!("send {cmd}: {e}"))
    }

    fn ask(&mut self, cmd: &str, prefix: &str, wait: Duration) -> Option<String> {
        self.send(cmd).ok()?;
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            let (msgs, used) = eiscp_parse(&self.buf);
            self.buf.drain(..used);
            for m in msgs {
                if let Some(v) = m.strip_prefix(prefix) {
                    return Some(v.to_string());
                }
            }
            let mut tmp = [0u8; 2048];
            match self.s.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(_) => {}
            }
        }
        None
    }
}

fn eiscp_input_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "2B" => "Network",
        "29" => "USB (front)",
        "2A" => "USB (rear)",
        "2C" => "USB",
        "2E" => "Bluetooth",
        "24" => "FM",
        "25" => "AM",
        "10" => "BD/DVD",
        "01" => "CBL/SAT",
        "02" => "Game",
        "05" => "PC",
        "12" => "TV",
        "22" => "Phono",
        "23" => "CD",
        "11" => "Strm Box",
        _ => return None,
    })
}

fn eiscp_status(c: &Control) -> Result<Status, String> {
    let mut s = EiscpSession::open(&c.ip, c.port)?;
    let mut st = Status { volume_unit: "level".into(), ..Default::default() };
    let p = s.ask("PWRQSTN", "PWR", ANSWER).ok_or("no answer to PWRQSTN")?;
    st.power = Some(p == "01");
    if let Some(v) = s.ask("SLIQSTN", "SLI", ANSWER) {
        st.network_input = matches!(v.as_str(), "2B" | "2E" | "29" | "2A" | "2C");
        st.input_name = eiscp_input_name(&v).map(str::to_string);
        st.input = Some(v);
    }
    if let Some(v) = s.ask("MVLQSTN", "MVL", ANSWER) {
        if let Ok(n) = u8::from_str_radix(v.trim(), 16) {
            st.volume = Some(n as f32);
        }
    }
    if let Some(v) = s.ask("AMTQSTN", "AMT", ANSWER) {
        st.mute = Some(v == "01");
    }
    Ok(st)
}

fn eiscp_cmd(c: &Control, cmd: &str) -> Result<(), String> {
    let mut s = EiscpSession::open(&c.ip, c.port)?;
    s.send(cmd)?;
    std::thread::sleep(Duration::from_millis(200));
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct EiscpHit {
    pub ip: String,
    pub model: String,
    pub port: u16,
}

/// Broadcast "!xECNQSTN" and collect eISCP devices.
pub fn eiscp_discover(wait: Duration) -> Vec<EiscpHit> {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let mut pkt = b"ISCP".to_vec();
    let data = b"!xECNQSTN\r";
    pkt.extend_from_slice(&16u32.to_be_bytes());
    pkt.extend_from_slice(&(data.len() as u32).to_be_bytes());
    pkt.extend_from_slice(&[1, 0, 0, 0]);
    pkt.extend_from_slice(data);
    let _ = sock.send_to(&pkt, "255.255.255.255:60128");
    let deadline = Instant::now() + wait;
    let mut hits: Vec<EiscpHit> = Vec::new();
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let (msgs, _) = eiscp_parse(&buf[..n]);
        for m in msgs {
            if let Some(rest) = m.strip_prefix("ECN") {
                let mut parts = rest.split('/');
                let model = parts.next().unwrap_or("").to_string();
                let port = parts.next().and_then(|p| p.parse().ok()).unwrap_or(60128);
                let ip = from.ip().to_string();
                if !hits.iter().any(|h| h.ip == ip) {
                    hits.push(EiscpHit { ip, model, port });
                }
            }
        }
    }
    hits
}

// ---------------------------------------------------------------------------
// Yamaha MusicCast

fn yxc_get(ip: &str, path: &str) -> Result<serde_json::Value, String> {
    let r = http::request(
        "GET",
        &format!("http://{ip}/YamahaExtendedControl/v1/{path}"),
        &[],
        &[],
        Duration::from_secs(3),
    )?;
    if r.status != 200 {
        return Err(format!("HTTP {}", r.status));
    }
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
    if v["response_code"].as_i64() != Some(0) {
        return Err(format!("Yamaha response_code {}", v["response_code"]));
    }
    Ok(v)
}

fn yamaha_status(c: &Control) -> Result<Status, String> {
    let v = yxc_get(&c.ip, "main/getStatus")?;
    let input = v["input"].as_str().unwrap_or("").to_string();
    Ok(Status {
        power: v["power"].as_str().map(|p| p == "on"),
        network_input: ["net_radio", "server", "airplay", "spotify", "bluetooth", "usb", "mc_link"].contains(&input.as_str()),
        input_name: Some(input.replace('_', " ")),
        input: Some(input),
        volume: v["volume"].as_f64().map(|x| x as f32),
        volume_unit: "level".into(),
        mute: v["mute"].as_bool(),
    })
}

// ---------------------------------------------------------------------------
// Public, protocol independent API

pub fn status(c: &Control) -> Result<Status, String> {
    match c.protocol {
        Protocol::PioneerLegacy => pioneer_status(c),
        Protocol::Eiscp => eiscp_status(c),
        Protocol::Denon => denon_status(c),
        Protocol::YamahaYxc => yamaha_status(c),
    }
}

pub fn power(c: &Control, on: bool) -> Result<(), String> {
    match c.protocol {
        Protocol::PioneerLegacy => pioneer_cmd(c, if on { "PO" } else { "PF" }),
        Protocol::Eiscp => eiscp_cmd(c, if on { "PWR01" } else { "PWR00" }),
        Protocol::Denon => denon_cmd(c, if on { "PWON" } else { "PWSTANDBY" }),
        Protocol::YamahaYxc => yxc_get(&c.ip, &format!("main/setPower?power={}", if on { "on" } else { "standby" })).map(|_| ()),
    }
}

pub fn volume_step(c: &Control, up: bool) -> Result<(), String> {
    match c.protocol {
        Protocol::PioneerLegacy => pioneer_cmd(c, if up { "VU" } else { "VD" }),
        Protocol::Eiscp => eiscp_cmd(c, if up { "MVLUP" } else { "MVLDOWN" }),
        Protocol::Denon => denon_cmd(c, if up { "MVUP" } else { "MVDOWN" }),
        Protocol::YamahaYxc => yxc_get(&c.ip, &format!("main/setVolume?volume={}&step=1", if up { "up" } else { "down" })).map(|_| ()),
    }
}

pub fn mute(c: &Control, on: bool) -> Result<(), String> {
    match c.protocol {
        Protocol::PioneerLegacy => pioneer_cmd(c, if on { "MO" } else { "MF" }),
        Protocol::Eiscp => eiscp_cmd(c, if on { "AMT01" } else { "AMT00" }),
        Protocol::Denon => denon_cmd(c, if on { "MUON" } else { "MUOFF" }),
        Protocol::YamahaYxc => yxc_get(&c.ip, &format!("main/setMute?enable={on}")).map(|_| ()),
    }
}

/// Switch to the input that plays DLNA streams.
pub fn select_network(c: &Control) -> Result<(), String> {
    match c.protocol {
        Protocol::PioneerLegacy => pioneer_cmd(c, "47FN"),
        Protocol::Eiscp => eiscp_cmd(c, "SLI2B"),
        Protocol::Denon => denon_cmd(c, "SINET"),
        // MusicCast switches to "server" by itself when a DLNA stream starts.
        Protocol::YamahaYxc => Ok(()),
    }
}

/// Detect which control protocol a host speaks. Read-only: only queries are sent.
pub fn probe(ip: &str) -> Option<(Control, Option<String>)> {
    if let Ok(mut s) = EiscpSession::open(ip, 60128) {
        if s.ask("PWRQSTN", "PWR", ANSWER).is_some() {
            let model = s
                .ask("NRIQSTN", "NRI", Duration::from_millis(1500))
                .and_then(|x| crate::dlna::tag_text(&x, "model"));
            return Some((Control { protocol: Protocol::Eiscp, ip: ip.into(), port: 60128 }, model));
        }
    }
    if let Ok(mut s) = pioneer_session(ip, 8102) {
        if s.ask("?P", &["PWR"], ANSWER).is_some() {
            return Some((Control { protocol: Protocol::PioneerLegacy, ip: ip.into(), port: 8102 }, None));
        }
    }
    if let Ok(mut s) = pioneer_session(ip, 23) {
        if s.ask("?P", &["PWR"], ANSWER).is_some() {
            return Some((Control { protocol: Protocol::PioneerLegacy, ip: ip.into(), port: 23 }, None));
        }
        if s.ask("PW?", &["PWON", "PWSTANDBY"], ANSWER).is_some() {
            return Some((Control { protocol: Protocol::Denon, ip: ip.into(), port: 23 }, None));
        }
    }
    if let Ok(v) = yxc_get(ip, "system/getDeviceInfo") {
        let model = v["model_name"].as_str().map(str::to_string);
        return Some((Control { protocol: Protocol::YamahaYxc, ip: ip.into(), port: 80 }, model));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eiscp_round_trip() {
        let p = eiscp_packet("PWRQSTN");
        assert_eq!(&p[..4], b"ISCP");
        let mut reply = b"ISCP".to_vec();
        let data = b"!1PWR01\x1a\r\n";
        reply.extend_from_slice(&16u32.to_be_bytes());
        reply.extend_from_slice(&(data.len() as u32).to_be_bytes());
        reply.extend_from_slice(&[1, 0, 0, 0]);
        reply.extend_from_slice(data);
        reply.extend_from_slice(b"ISC"); // partial next packet
        let (msgs, used) = eiscp_parse(&reply);
        assert_eq!(msgs, vec!["PWR01".to_string()]);
        assert_eq!(used, 16 + data.len());
    }

    #[test]
    fn input_names() {
        assert_eq!(pioneer_input_name("47"), Some("DLNA Renderer"));
        assert_eq!(eiscp_input_name("2B"), Some("Network"));
    }
}
