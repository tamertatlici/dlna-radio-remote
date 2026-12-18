//! Stream relay: serves any station as a plain HTTP audio stream that old
//! DLNA renderers can play.
//!
//! * HLS (`.m3u8`) stations: segments are fetched and the audio elementary
//!   stream (ADTS AAC or MPEG audio) is extracted from MPEG-TS or packed-audio
//!   segments and sent as one continuous stream. No re-encoding.
//! * Shoutcast/Icecast stations: bytes are passed through.

use crate::http;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const UA: &str = "Mozilla/5.0 (Linux; Android 14) Radio/0.1";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .user_agent(UA)
        .build()
}

// ---------------------------------------------------------------------------
// Now playing: the latest title each relayed station announced

fn titles() -> &'static Mutex<HashMap<String, (String, Instant)>> {
    static T: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_title(src: &str, title: &str) {
    if let Ok(mut m) = titles().lock() {
        m.insert(src.to_string(), (title.trim().to_string(), Instant::now()));
    }
}

/// The title (usually "Artist - Song") the station most recently sent while
/// being relayed, if any arrived in the last 15 minutes. Empty titles count as
/// "nothing announced" and return `None`.
pub fn now_playing(src: &str) -> Option<String> {
    let m = titles().lock().ok()?;
    let (t, at) = m.get(src)?;
    if t.is_empty() || at.elapsed() > Duration::from_secs(900) {
        return None;
    }
    Some(t.clone())
}

/// `StreamTitle` from an Icecast/Shoutcast metadata block.
pub fn icy_stream_title(meta: &[u8]) -> Option<String> {
    // Many Shoutcast servers send Latin-1/Latin-5 bytes rather than UTF-8.
    let text: String = match std::str::from_utf8(meta) {
        Ok(s) => s.to_string(),
        Err(_) => meta.iter().map(|&b| b as char).collect(),
    };
    let text = text.trim_end_matches('\0');
    let start = text.find("StreamTitle='")? + "StreamTitle='".len();
    let rest = &text[start..];
    let end = rest.find("';").unwrap_or_else(|| rest.trim_end_matches('\'').len());
    Some(rest[..end].trim().to_string())
}

/// Removes in-band ICY metadata blocks from a stream and reports each title.
pub struct IcyReader<R> {
    inner: R,
    metaint: usize,
    left: usize,
    on_title: Box<dyn FnMut(String) + Send>,
}

impl<R: Read> IcyReader<R> {
    pub fn new(inner: R, metaint: usize, on_title: Box<dyn FnMut(String) + Send>) -> Self {
        IcyReader { inner, metaint, left: metaint, on_title }
    }
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.metaint == 0 {
            return self.inner.read(buf);
        }
        if self.left == 0 {
            let mut len = [0u8; 1];
            self.inner.read_exact(&mut len)?;
            let n = len[0] as usize * 16;
            if n > 0 {
                let mut meta = vec![0u8; n];
                self.inner.read_exact(&mut meta)?;
                if let Some(t) = icy_stream_title(&meta) {
                    (self.on_title)(t);
                }
            }
            self.left = self.metaint;
        }
        let want = buf.len().min(self.left);
        let n = self.inner.read(&mut buf[..want])?;
        self.left -= n;
        Ok(n)
    }
}

pub fn is_hls(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    path.ends_with(".m3u8") || path.ends_with(".m3u")
}

// ---------------------------------------------------------------------------
// Playlist parsing

#[derive(Debug, Default, PartialEq)]
pub struct MediaPlaylist {
    pub target_duration: f32,
    pub segments: Vec<String>,
    /// EXTINF title of each segment (same order as `segments`), often empty.
    pub titles: Vec<String>,
    pub ended: bool,
}

/// If `text` is a master playlist, return the chosen variant URL.
pub fn pick_variant(text: &str, base: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut best: Option<(u64, String)> = None;
    for (i, l) in lines.iter().enumerate() {
        if let Some(attrs) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let bw = attrs
                .split(',')
                .find_map(|a| a.trim().strip_prefix("BANDWIDTH="))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let Some(uri) = lines[i + 1..].iter().find(|x| !x.is_empty() && !x.starts_with('#')) else {
                continue;
            };
            // Prefer the best quality up to ~400 kbit/s; renderers do not need more.
            let score = if bw <= 400_000 { bw + 1_000_000 } else { 1_000_000u64.saturating_sub(bw / 1000) };
            if best.as_ref().map_or(true, |(s, _)| score > *s) {
                best = Some((score, http::join(base, uri)));
            }
        }
    }
    best.map(|(_, u)| u)
}

pub fn parse_media(text: &str, base: &str) -> MediaPlaylist {
    let mut p = MediaPlaylist { target_duration: 6.0, ..Default::default() };
    let mut title = String::new();
    for l in text.lines().map(str::trim) {
        if let Some(v) = l.strip_prefix("#EXT-X-TARGETDURATION:") {
            p.target_duration = v.trim().parse().unwrap_or(6.0);
        } else if let Some(v) = l.strip_prefix("#EXTINF:") {
            title = v.split_once(',').map(|(_, t)| t.trim().to_string()).unwrap_or_default();
        } else if l.starts_with("#EXT-X-ENDLIST") {
            p.ended = true;
        } else if !l.is_empty() && !l.starts_with('#') {
            p.segments.push(http::join(base, l));
            p.titles.push(std::mem::take(&mut title));
        }
    }
    p
}

// ---------------------------------------------------------------------------
// Audio extraction

/// Codec of an elementary audio stream, from its first frame header.
pub fn sniff_codec(data: &[u8]) -> Option<&'static str> {
    let i = data.windows(2).position(|w| w[0] == 0xFF && (w[1] & 0xE0) == 0xE0)?;
    let layer = (data[i + 1] >> 1) & 0x3;
    Some(if layer == 0 { "audio/aac" } else { "audio/mpeg" })
}

fn syncsafe(b: &[u8]) -> usize {
    ((b[0] as usize & 0x7f) << 21) | ((b[1] as usize & 0x7f) << 14) | ((b[2] as usize & 0x7f) << 7) | (b[3] as usize & 0x7f)
}

/// Remove leading ID3v2 tags (packed audio segments start with one).
pub fn strip_id3(mut data: &[u8]) -> &[u8] {
    while data.len() >= 10 && &data[..3] == b"ID3" {
        let footer = if data[5] & 0x10 != 0 { 10 } else { 0 };
        let total = 10 + syncsafe(&data[6..10]) + footer;
        if total > data.len() {
            return &[];
        }
        data = &data[total..];
    }
    data
}

/// Extract the first audio PES stream (stream_id 0xC0-0xDF) from MPEG-TS.
pub fn ts_audio(data: &[u8]) -> Vec<u8> {
    let mut audio_pid: Option<u16> = None;
    let mut out = Vec::with_capacity(data.len());
    let mut in_pes = false;
    let start = data.iter().position(|&b| b == 0x47).unwrap_or(0);
    for pkt in data[start..].chunks_exact(188) {
        if pkt[0] != 0x47 {
            continue;
        }
        let pusi = pkt[1] & 0x40 != 0;
        let pid = (((pkt[1] & 0x1f) as u16) << 8) | pkt[2] as u16;
        let afc = (pkt[3] >> 4) & 0x3;
        if afc == 0 || afc == 2 {
            continue;
        }
        let mut off = 4;
        if afc == 3 {
            off += 1 + pkt[4] as usize;
        }
        if off >= 188 {
            continue;
        }
        let payload = &pkt[off..];
        if pusi && payload.len() >= 9 && payload[..3] == [0, 0, 1] {
            let sid = payload[3];
            if (0xC0..=0xDF).contains(&sid) && audio_pid.map_or(true, |p| p == pid) {
                audio_pid = Some(pid);
                let start = 9 + payload[8] as usize;
                if start <= payload.len() {
                    out.extend_from_slice(&payload[start..]);
                }
                in_pes = true;
                continue;
            }
            if Some(pid) == audio_pid {
                in_pes = false;
            }
        }
        if in_pes && Some(pid) == audio_pid && !pusi {
            out.extend_from_slice(payload);
        }
    }
    out
}

/// Turn one HLS segment into raw audio frames.
pub fn segment_audio(seg: &[u8]) -> Result<Vec<u8>, String> {
    let body = strip_id3(seg);
    if body.len() >= 188 * 2 && body[0] == 0x47 && body[188] == 0x47 {
        let a = ts_audio(body);
        if a.is_empty() {
            return Err("no audio stream in MPEG-TS segment".into());
        }
        return Ok(a);
    }
    if body.len() > 8 && (&body[4..8] == b"ftyp" || &body[4..8] == b"moof" || &body[4..8] == b"styp") {
        return Err("fragmented MP4 segments are not supported yet".into());
    }
    Ok(body.to_vec())
}

// ---------------------------------------------------------------------------
// Pumps

/// Writes stream bytes; `headers` is called once with the content type before the first byte.
pub trait Sink {
    fn headers(&mut self, content_type: &str) -> std::io::Result<()>;
    fn data(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}

fn get_bytes(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let resp = agent.get(url).call().map_err(|e| format!("GET {url}: {e}"))?;
    let mut v = Vec::new();
    resp.into_reader().take(limit).read_to_end(&mut v).map_err(|e| format!("read {url}: {e}"))?;
    Ok(v)
}

fn seg_key(url: &str) -> String {
    url.split('?').next().unwrap_or(url).to_string()
}

/// Relay an HLS station until the sink fails or `stop` is set.
pub fn pump_hls(src: &str, sink: &mut dyn Sink, stop: &AtomicBool) -> Result<(), String> {
    let agent = agent();
    let first = String::from_utf8_lossy(&get_bytes(&agent, src, 1 << 20)?).into_owned();
    let media_url = if first.contains("#EXT-X-STREAM-INF") {
        pick_variant(&first, src).ok_or("master playlist without variants")?
    } else {
        src.to_string()
    };
    let mut seen: VecDeque<String> = VecDeque::new();
    let mut started = false;
    let mut failures = 0;
    while !stop.load(Ordering::Relaxed) {
        let text = match get_bytes(&agent, &media_url, 1 << 20) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                failures += 1;
                if failures > 5 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let pl = parse_media(&text, &media_url);
        if pl.segments.is_empty() {
            return Err("empty media playlist".into());
        }
        // Start near the live edge: the last three segments.
        let skip = if started || !seen.is_empty() { 0 } else { pl.segments.len().saturating_sub(3) };
        for (i, seg) in pl.segments.iter().enumerate().skip(skip) {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let key = seg_key(seg);
            if seen.contains(&key) {
                continue;
            }
            let raw = match get_bytes(&agent, seg, 8 << 20) {
                Ok(r) => r,
                Err(e) => {
                    failures += 1;
                    if failures > 5 {
                        return Err(e);
                    }
                    continue;
                }
            };
            failures = 0;
            let audio = segment_audio(&raw)?;
            if !started {
                let ct = sniff_codec(&audio).unwrap_or("audio/aac");
                sink.headers(ct).map_err(|e| format!("client: {e}"))?;
                started = true;
            }
            sink.data(&audio).map_err(|e| format!("client: {e}"))?;
            set_title(src, pl.titles.get(i).map(String::as_str).unwrap_or(""));
            seen.push_back(key);
            if seen.len() > 64 {
                seen.pop_front();
            }
        }
        if pl.ended {
            return Ok(());
        }
        let wait = (pl.target_duration / 2.0).clamp(1.0, 5.0);
        std::thread::sleep(Duration::from_secs_f32(wait));
    }
    Ok(())
}

fn normalize_ct(ct: &str) -> String {
    let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match ct.as_str() {
        "audio/aacp" | "audio/x-aac" | "audio/aac" => "audio/aac".into(),
        "audio/mp3" | "audio/x-mp3" | "audio/mpeg3" | "audio/mpeg" => "audio/mpeg".into(),
        "" | "application/octet-stream" => "audio/mpeg".into(),
        other => other.to_string(),
    }
}

/// Pass a Shoutcast/Icecast stream through. Falls back to a raw socket for
/// servers that answer with the non-HTTP "ICY 200 OK" status line.
pub fn pump_direct(src: &str, sink: &mut dyn Sink, stop: &AtomicBool) -> Result<(), String> {
    let (reader, ct, metaint): (Box<dyn Read + Send>, String, usize) = match agent().get(src).set("Icy-MetaData", "1").call() {
        Ok(resp) => {
            let ct = normalize_ct(resp.header("Content-Type").unwrap_or(""));
            let metaint = resp.header("icy-metaint").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            (Box::new(resp.into_reader()), ct, metaint)
        }
        Err(e) if src.starts_with("http://") => raw_get(src).map_err(|e2| format!("{e}; raw: {e2}"))?,
        Err(e) => return Err(format!("GET {src}: {e}")),
    };
    let key = src.to_string();
    let mut reader = IcyReader::new(reader, metaint, Box::new(move |t| set_title(&key, &t)));
    let mut buf = vec![0u8; 16 * 1024];
    let mut first = true;
    while !stop.load(Ordering::Relaxed) {
        let n = reader.read(&mut buf).map_err(|e| format!("source: {e}"))?;
        if n == 0 {
            return Err("source ended".into());
        }
        if first {
            let ct = if ct == "audio/mpeg" { sniff_codec(&buf[..n]).unwrap_or("audio/mpeg").to_string() } else { ct.clone() };
            sink.headers(&ct).map_err(|e| format!("client: {e}"))?;
            first = false;
        }
        sink.data(&buf[..n]).map_err(|e| format!("client: {e}"))?;
    }
    Ok(())
}

fn raw_get(src: &str) -> Result<(Box<dyn Read + Send>, String, usize), String> {
    let mut url = src.to_string();
    for _ in 0..5 {
        let u = http::Url::parse(&url)?;
        if u.https {
            return Err("ICY over HTTPS is not supported".into());
        }
        let addr = std::net::ToSocketAddrs::to_socket_addrs(&(u.host.as_str(), u.port))
            .map_err(|e| e.to_string())?
            .next()
            .ok_or("no address")?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(20))).ok();
        let req = format!("GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: {UA}\r\nAccept: */*\r\nIcy-MetaData: 1\r\n\r\n", u.path, u.host);
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        let mut r = BufReader::new(s);
        let mut status = String::new();
        r.read_line(&mut status).map_err(|e| e.to_string())?;
        let mut ct = String::new();
        let mut location = None;
        let mut metaint = 0usize;
        loop {
            let mut line = String::new();
            r.read_line(&mut line).map_err(|e| e.to_string())?;
            let l = line.trim();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-type" => ct = v.trim().to_string(),
                    "location" => location = Some(v.trim().to_string()),
                    "icy-metaint" => metaint = v.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        let code: u16 = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        if (300..400).contains(&code) {
            if let Some(l) = location {
                url = http::join(&url, &l);
                continue;
            }
        }
        if code != 200 {
            return Err(format!("status {}", status.trim()));
        }
        return Ok((Box::new(r), normalize_ct(&ct), metaint));
    }
    Err("too many redirects".into())
}

pub fn pump(src: &str, sink: &mut dyn Sink, stop: &AtomicBool) -> Result<(), String> {
    if is_hls(src) {
        pump_hls(src, sink, stop)
    } else {
        pump_direct(src, sink, stop)
    }
}

// ---------------------------------------------------------------------------
// Equalizer (home server only): decode with ffmpeg, shape the sound, send MP3.

/// Three-band equalizer in dB, -12..12 each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Equalizer {
    pub bass: i32,
    pub mid: i32,
    pub treble: i32,
}

impl Equalizer {
    pub fn clamped(self) -> Self {
        Equalizer { bass: self.bass.clamp(-12, 12), mid: self.mid.clamp(-12, 12), treble: self.treble.clamp(-12, 12) }
    }

    pub fn is_flat(&self) -> bool {
        self.bass == 0 && self.mid == 0 && self.treble == 0
    }

    /// ffmpeg filter chain; the level is lowered by the largest boost first so nothing clips.
    fn filter(&self) -> String {
        let headroom = [self.bass, self.mid, self.treble, 0].into_iter().max().unwrap_or(0);
        format!(
            "volume=-{headroom}dB,bass=g={}:f=100:w=0.7,equalizer=f=1000:t=o:w=1.5:g={},treble=g={}:f=8000:w=0.7",
            self.bass, self.mid, self.treble
        )
    }

    fn key(&self) -> String {
        format!("{},{},{}", self.bass, self.mid, self.treble)
    }

    fn parse(s: &str) -> Option<Self> {
        let v: Vec<i32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 3).then(|| Equalizer { bass: v[0], mid: v[1], treble: v[2] }.clamped())
    }
}

/// True when ffmpeg is installed (the equalizer needs it).
pub fn ffmpeg_available() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| {
        std::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// Channel key for a station with an equalizer applied.
fn eq_key(src: &str, eq: Option<Equalizer>) -> String {
    match eq.filter(|e| !e.is_flat()) {
        Some(e) => format!("{src}#eq={}", e.key()),
        None => src.to_string(),
    }
}

fn split_key(key: &str) -> (&str, Option<Equalizer>) {
    match key.rsplit_once("#eq=") {
        Some((src, e)) => (src, Equalizer::parse(e)),
        None => (key, None),
    }
}

/// Apply the equalizer to `src` and send 256 kbit/s AAC (ADTS), the format older
/// receivers start most reliably (MP3 stalled a Pioneer VSX-824).
///
/// The station is fetched by our own pump (fast HLS start, ICY titles) and fed to
/// ffmpeg, which only decodes, filters and encodes.
fn pump_eq(src: &str, eq: Equalizer, sink: &mut dyn Sink) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let args: Vec<String> = [
        "-hide_banner", "-loglevel", "error", "-fflags", "nobuffer", "-probesize", "32768", "-analyzeduration", "500000",
        "-i", "pipe:0", "-vn", "-ac", "2", "-af", &eq.filter(), "-c:a", "aac", "-b:a", "256k", "-flush_packets", "1",
        "-f", "adts", "pipe:1",
    ]
    .iter()
    .map(|a| a.to_string())
    .collect();
    let mut child = Command::new("ffmpeg")
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    let stdin = child.stdin.take().ok_or("ffmpeg: no input")?;
    let stop = Arc::new(AtomicBool::new(false));
    struct Feed(std::process::ChildStdin);
    impl Sink for Feed {
        fn headers(&mut self, _ct: &str) -> std::io::Result<()> {
            Ok(())
        }
        fn data(&mut self, b: &[u8]) -> std::io::Result<()> {
            self.0.write_all(b)
        }
    }
    let (s2, stop2) = (src.to_string(), stop.clone());
    let feeder = std::thread::Builder::new()
        .name("ffmpeg-feed".into())
        .spawn(move || {
            let mut feed = Feed(stdin);
            let _ = pump(&s2, &mut feed, &stop2);
            // dropping `feed` closes ffmpeg's input, which ends it
        })
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("ffmpeg: no output")?;
    let mut buf = vec![0u8; 16 * 1024];
    let mut started = false;
    let res = loop {
        match out.read(&mut buf) {
            Ok(0) => break Err("station ended".to_string()),
            Ok(n) => {
                if !started {
                    if let Err(e) = sink.headers("audio/aac") {
                        break Err(format!("client: {e}"));
                    }
                    started = true;
                }
                if let Err(e) = sink.data(&buf[..n]) {
                    break Err(format!("client: {e}"));
                }
            }
            Err(e) => break Err(format!("ffmpeg: {e}")),
        }
    };
    stop.store(true, Ordering::Relaxed);
    let _ = child.kill();
    let _ = child.wait();
    let _ = feeder.join();
    res
}

// ---------------------------------------------------------------------------
// Shared channels: one upstream fetch per station, any number of listeners.
//
// A channel starts when a station is requested (or prewarmed just before a
// receiver is told to play it) and keeps a short buffer of recent audio. A new
// listener first gets that buffer in one burst, so receivers start quickly and
// the second connection many receivers make costs nothing.

/// Most memory one channel may hold.
const RING_BYTES: usize = 1 << 20;
/// How much recent audio a new listener receives at once: at most this old...
const BURST: Duration = Duration::from_secs(12);
/// ...and at most this many bytes (about 10 s at 256 kbit/s); a receiver given
/// a whole minute at once can stall.
const BURST_BYTES: usize = 320 * 1024;
/// Keep fetching this long after the last listener left (quick return to a station).
const IDLE: Duration = Duration::from_secs(45);

struct ChanState {
    ct: Option<String>,
    chunks: VecDeque<(u64, Instant, Arc<Vec<u8>>)>,
    next_seq: u64,
    bytes: usize,
    ended: Option<String>,
    listeners: usize,
    last_seen: Instant,
}

pub struct Channel {
    st: Mutex<ChanState>,
    cv: Condvar,
}

fn channels() -> &'static Mutex<HashMap<String, Arc<Channel>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<Channel>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

struct ChanSink(Arc<Channel>);

impl Sink for ChanSink {
    fn headers(&mut self, ct: &str) -> std::io::Result<()> {
        let mut g = self.0.st.lock().map_err(|_| std::io::Error::other("poisoned"))?;
        g.ct = Some(ct.to_string());
        self.0.cv.notify_all();
        Ok(())
    }

    fn data(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let mut g = self.0.st.lock().map_err(|_| std::io::Error::other("poisoned"))?;
        if g.listeners == 0 && g.last_seen.elapsed() > IDLE {
            return Err(std::io::Error::other("idle"));
        }
        let seq = g.next_seq;
        g.next_seq += 1;
        g.bytes += bytes.len();
        g.chunks.push_back((seq, Instant::now(), Arc::new(bytes.to_vec())));
        while g.bytes > RING_BYTES && g.chunks.len() > 1 {
            if let Some((_, _, c)) = g.chunks.pop_front() {
                g.bytes -= c.len();
            }
        }
        self.0.cv.notify_all();
        Ok(())
    }
}

/// The running channel for `src`, started if needed.
fn channel(src: &str) -> Arc<Channel> {
    let mut map = channels().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = map.get(src) {
        let mut g = c.st.lock().unwrap_or_else(|e| e.into_inner());
        if g.ended.is_none() {
            g.last_seen = Instant::now();
            return c.clone();
        }
    }
    let ch = Arc::new(Channel {
        st: Mutex::new(ChanState {
            ct: None,
            chunks: VecDeque::new(),
            next_seq: 0,
            bytes: 0,
            ended: None,
            listeners: 0,
            last_seen: Instant::now(),
        }),
        cv: Condvar::new(),
    });
    map.insert(src.to_string(), ch.clone());
    let (c2, s2) = (ch.clone(), src.to_string());
    let _ = std::thread::Builder::new().name("relay-source".into()).spawn(move || {
        static NEVER: AtomicBool = AtomicBool::new(false);
        let (src, eq) = split_key(&s2);
        let r = match eq {
            Some(e) if ffmpeg_available() => pump_eq(src, e, &mut ChanSink(c2.clone())),
            _ => pump(src, &mut ChanSink(c2.clone()), &NEVER),
        };
        {
            let mut g = c2.st.lock().unwrap_or_else(|e| e.into_inner());
            g.ended = Some(r.err().unwrap_or_else(|| "ended".into()));
            c2.cv.notify_all();
        }
        let mut map = channels().lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&s2).is_some_and(|c| Arc::ptr_eq(c, &c2)) {
            map.remove(&s2);
        }
    });
    ch
}

/// Start fetching a station now, so it is ready when a receiver or player asks for it.
pub fn prewarm(src: &str) {
    channel(src);
}

/// Start a station with an equalizer applied (falls back to the plain station when flat).
pub fn prewarm_eq(src: &str, eq: Option<Equalizer>) {
    channel(&eq_key(src, eq));
}

// Numbered slots: /slot/N always plays whatever station is assigned to N, so a
// receiver preset that stores the slot address follows later changes.
fn slots() -> &'static Mutex<HashMap<u32, String>> {
    static S: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Assign `src` (with an optional equalizer) to slot `n`; `None` clears it.
pub fn set_slot(n: u32, src: Option<&str>, eq: Option<Equalizer>) {
    if let Ok(mut m) = slots().lock() {
        match src {
            Some(s) => {
                m.insert(n, eq_key(s, eq));
            }
            None => {
                m.remove(&n);
            }
        }
    }
}

/// The audio type a station delivers (audio/aac or audio/mpeg), waiting up to
/// `wait` for the first bytes. Starts the station if it is not running yet.
pub fn content_type(src: &str, wait: Duration) -> Option<String> {
    let ch = channel(src);
    let mut g = ch.st.lock().ok()?;
    let end = Instant::now() + wait;
    while g.ct.is_none() && g.ended.is_none() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        g = ch.cv.wait_timeout(g, left).ok()?.0;
    }
    g.ct.clone()
}

/// Stream a channel to one listener until it disconnects or the source ends.
fn listen(src: &str, sink: &mut dyn Sink) -> Result<(), String> {
    let ch = channel(src);
    let mut g = ch.st.lock().map_err(|_| "poisoned")?;
    g.listeners += 1;
    let res = (|| {
        let deadline = Instant::now() + Duration::from_secs(25);
        while g.ct.is_none() && g.ended.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("station did not start in time".to_string());
            }
            g = ch.cv.wait_timeout(g, left).map_err(|_| "poisoned")?.0;
        }
        let Some(ct) = g.ct.clone() else {
            return Err(g.ended.clone().unwrap_or_default());
        };
        let now = Instant::now();
        let mut seq = g.next_seq;
        let mut taken = 0usize;
        for c in g.chunks.iter().rev() {
            if now.duration_since(c.1) > BURST || taken + c.2.len() > BURST_BYTES {
                break;
            }
            taken += c.2.len();
            seq = c.0;
        }
        drop(g);
        sink.headers(&ct).map_err(|e| format!("client: {e}"))?;
        loop {
            let (batch, ended) = {
                let mut g = ch.st.lock().map_err(|_| "poisoned")?;
                loop {
                    let oldest = g.chunks.front().map_or(g.next_seq, |c| c.0);
                    if seq < oldest {
                        seq = oldest; // this listener fell behind; skip ahead
                    }
                    if seq < g.next_seq || g.ended.is_some() {
                        break;
                    }
                    let (ng, to) = ch.cv.wait_timeout(g, Duration::from_secs(30)).map_err(|_| "poisoned")?;
                    g = ng;
                    if to.timed_out() && seq >= g.next_seq {
                        return Err("source stalled".to_string());
                    }
                }
                let batch: Vec<Arc<Vec<u8>>> = g.chunks.iter().filter(|c| c.0 >= seq).map(|c| c.2.clone()).collect();
                seq = g.next_seq;
                let ended = if batch.is_empty() { g.ended.clone() } else { None };
                (batch, ended)
            };
            if let Some(e) = ended {
                return Err(e);
            }
            for b in batch {
                sink.data(&b).map_err(|e| format!("client: {e}"))?;
            }
        }
    })();
    let mut g = ch.st.lock().unwrap_or_else(|e| e.into_inner());
    g.listeners -= 1;
    g.last_seen = Instant::now();
    res
}

// ---------------------------------------------------------------------------
// HTTP server

struct HttpSink<'a> {
    s: &'a mut TcpStream,
    /// MIME type the renderer was told about (for example audio/vnd.dlna.adts).
    aac_type: Option<String>,
}

impl Sink for HttpSink<'_> {
    fn headers(&mut self, ct: &str) -> std::io::Result<()> {
        let ct = match (&self.aac_type, ct) {
            (Some(t), "audio/aac") => t.as_str(),
            _ => ct,
        };
        write!(
            self.s,
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nCache-Control: no-cache\r\nConnection: close\r\nAccept-Ranges: none\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000\r\n\r\n"
        )
    }

    fn data(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.s.write_all(bytes)
    }
}

pub struct RelayServer {
    port: AtomicU16,
    stop: Arc<AtomicBool>,
}

impl RelayServer {
    /// Bind on all interfaces. `port` 0 picks a free port.
    pub fn start(port: u16) -> Result<Arc<RelayServer>, String> {
        let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| format!("relay bind: {e}"))?;
        let actual = listener.local_addr().map_err(|e| e.to_string())?.port();
        let server = Arc::new(RelayServer { port: AtomicU16::new(actual), stop: Arc::new(AtomicBool::new(false)) });
        let stop = server.stop.clone();
        std::thread::Builder::new()
            .name("relay-accept".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(conn) = conn else { continue };
                    let stop = stop.clone();
                    let _ = std::thread::Builder::new().name("relay-client".into()).spawn(move || handle(conn, &stop));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(server)
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    /// Relay URL for `src`. `aac_type` overrides the Content-Type sent for AAC.
    pub fn url_for(&self, local_ip: &str, src: &str, aac_type: Option<&str>) -> String {
        static NONCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NONCE.fetch_add(1, Ordering::Relaxed);
        let mut u = format!("http://{local_ip}:{}/r?u={}&n={n}", self.port(), http::urlencode(src));
        if let Some(t) = aac_type {
            u.push_str("&t=");
            u.push_str(&http::urlencode(t));
        }
        u
    }

    /// Relay URL for `src` with the equalizer applied (sent as AAC).
    pub fn url_for_eq(&self, local_ip: &str, src: &str, eq: Equalizer, aac_type: Option<&str>) -> String {
        format!("{}&e={}", self.url_for(local_ip, src, aac_type), http::urlencode(&eq.key()))
    }
}

fn handle(mut conn: TcpStream, stop: &AtomicBool) {
    conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
    conn.set_write_timeout(Some(Duration::from_secs(30))).ok();
    let peer = conn.peer_addr().ok();
    let mut reader = BufReader::new(match conn.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    });
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut l = String::new();
        match reader.read_line(&mut l) {
            Ok(0) | Err(_) => break,
            Ok(_) if l.trim().is_empty() => break,
            Ok(_) => {}
        }
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    // GET /now?u=<station url> -> {"title":"Artist - Song"} for whatever is being relayed.
    if let Some(q) = target.strip_prefix("/now?") {
        let src = q.split('&').find_map(|kv| kv.strip_prefix("u=")).map(http::urldecode).unwrap_or_default();
        let title = now_playing(&src).unwrap_or_default();
        let body = format!("{{\"title\":\"{}\"}}", title.replace('\\', "\\\\").replace('"', "\\\"").replace(|c: char| c.is_control(), " "));
        let _ = conn.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-cache\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        );
        return;
    }
    // GET /slot/N: the station assigned to slot N (receiver presets point here).
    if let Some(n) = target.strip_prefix("/slot/").and_then(|x| x.split(['?', '/']).next()).and_then(|x| x.parse::<u32>().ok()) {
        let key = slots().lock().ok().and_then(|m| m.get(&n).cloned());
        let Some(key) = key else {
            let _ = conn.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        let (src, eq) = split_key(&key);
        if method == "HEAD" {
            prewarm(&key);
            let ct = if eq.is_some() || is_hls(src) { "audio/aac" } else { "audio/mpeg" };
            let _ = HttpSink { s: &mut conn, aac_type: None }.headers(ct);
            return;
        }
        let mut sink = HttpSink { s: &mut conn, aac_type: None };
        if let Err(e) = listen(&key, &mut sink) {
            eprintln!("slot {n} {peer:?}: {e}");
        }
        return;
    }
    let query = target.strip_prefix("/r?").unwrap_or("");
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
            .map(http::urldecode)
    };
    let aac_type = param("t").filter(|t| t.starts_with("audio/"));
    let eq = param("e").and_then(|e| Equalizer::parse(&e));
    let Some(src) = param("u").filter(|s| s.starts_with("http")) else {
        let _ = conn.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    if method == "HEAD" {
        prewarm(&eq_key(&src, eq));
        let ct = if eq.is_some_and(|e| !e.is_flat()) || is_hls(&src) { "audio/aac" } else { "audio/mpeg" };
        let _ = HttpSink { s: &mut conn, aac_type }.headers(ct);
        return;
    }
    if method != "GET" {
        let _ = conn.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let _ = stop;
    let mut sink = HttpSink { s: &mut conn, aac_type };
    let result = listen(&eq_key(&src, eq), &mut sink);
    if let Err(e) = result {
        eprintln!("relay {peer:?} {src}: {e}");
    }
}

/// Address of this device on the interface that reaches `peer` (no packets are sent).
pub fn local_ip_for(peer: &str) -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    let target: SocketAddr = format!("{peer}:9").parse().ok()?;
    s.connect(target).ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_variant() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=320000\nhigh.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nvideo.m3u8\n";
        assert_eq!(pick_variant(m, "https://x.com/live/master.m3u8").unwrap(), "https://x.com:443/live/high.m3u8");
    }

    #[test]
    fn parses_media() {
        let m = "#EXTM3U\n#EXT-X-TARGETDURATION:7\n#EXTINF:6.0,\nseg1.ts?s=1\n#EXTINF:6.0,\nhttps://cdn.x/seg2.ts\n";
        let p = parse_media(m, "https://x.com/a/chunks.m3u8");
        assert_eq!(p.target_duration, 7.0);
        assert_eq!(p.segments, vec!["https://x.com:443/a/seg1.ts?s=1".to_string(), "https://cdn.x/seg2.ts".to_string()]);
    }

    #[test]
    fn strips_id3_and_sniffs() {
        let mut d = b"ID3\x04\x00\x00\x00\x00\x00\x05abcde".to_vec();
        d.extend_from_slice(&[0xFF, 0xF1, 0x50, 0x80]);
        let body = strip_id3(&d);
        assert_eq!(body, &[0xFF, 0xF1, 0x50, 0x80]);
        assert_eq!(sniff_codec(body), Some("audio/aac"));
        assert_eq!(sniff_codec(&[0xFF, 0xFB, 0x90, 0x00]), Some("audio/mpeg"));
    }

    #[test]
    fn demuxes_ts() {
        // One PES packet split over two TS packets on PID 0x101.
        let mut ts = Vec::new();
        let mut p1 = vec![0x47, 0x41, 0x01, 0x10];
        p1.extend_from_slice(&[0, 0, 1, 0xC0, 0, 0, 0x80, 0x80, 5, 1, 2, 3, 4, 5]);
        p1.extend(std::iter::repeat(0xAA).take(188 - p1.len()));
        let mut p2 = vec![0x47, 0x01, 0x01, 0x11];
        p2.extend(std::iter::repeat(0xBB).take(184));
        let mut other = vec![0x47, 0x40, 0x00, 0x10];
        other.extend(std::iter::repeat(0xCC).take(184));
        ts.extend(p1);
        ts.extend(other);
        ts.extend(p2);
        let a = ts_audio(&ts);
        assert_eq!(a.len(), (188 - 4 - 14) + 184);
        assert!(a.iter().all(|&b| b == 0xAA || b == 0xBB));
    }

    #[test]
    fn reads_extinf_titles() {
        let m = "#EXTM3U\n#EXTINF:9.9,KiSS 92.5 Toronto\na.aac\n#EXTINF:9.5,\nad_1.aac\n";
        let p = parse_media(m, "https://x.com/p.m3u8");
        assert_eq!(p.titles, vec!["KiSS 92.5 Toronto".to_string(), String::new()]);
    }

    #[test]
    fn strips_icy_metadata() {
        let mut src = b"abcd".to_vec();
        let meta = b"StreamTitle='Ashe - Stop The Wedding!';StreamUrl='';";
        let blocks = (meta.len() + 15) / 16;
        src.push(blocks as u8);
        src.extend_from_slice(meta);
        src.extend(std::iter::repeat(0).take(blocks * 16 - meta.len()));
        src.extend_from_slice(b"efgh");
        src.push(0);
        src.extend_from_slice(b"ij");
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let mut r = IcyReader::new(&src[..], 4, Box::new(move |t| g.lock().unwrap().push(t)));
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefghij");
        assert_eq!(got.lock().unwrap().as_slice(), ["Ashe - Stop The Wedding!".to_string()]);
        assert_eq!(icy_stream_title(b"StreamTitle='It's Me - Song';\0\0").as_deref(), Some("It's Me - Song"));
    }

    #[test]
    fn remembers_titles() {
        set_title("test://a", "Artist - Song");
        assert_eq!(now_playing("test://a").as_deref(), Some("Artist - Song"));
        set_title("test://a", "");
        assert_eq!(now_playing("test://a"), None);
    }

    #[test]
    fn detects_hls() {
        assert!(is_hls("https://x/a/playlist.m3u8?s=1"));
        assert!(!is_hls("https://x/stream.aac"));
    }
}
