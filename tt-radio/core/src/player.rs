//! Plays a station on a network device: wakes the receiver, chooses how the
//! receiver gets the stream (directly or through the relay) and starts it.

use crate::discover::Device;
use crate::dlna;
use crate::receiver;
use crate::relay::{self, RelayServer};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What we learned about each renderer, so switching stations needs only the
/// two calls that start playback. Keyed by the renderer's description URL.
#[derive(Default)]
struct Known {
    sinks: Option<Vec<String>>,
    /// When the receiver was last seen switched on.
    on_at: Option<Instant>,
}

fn known() -> &'static Mutex<HashMap<String, Known>> {
    static K: OnceLock<Mutex<HashMap<String, Known>>> = OnceLock::new();
    K.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayResult {
    /// "relay" (this phone feeds the receiver) or "direct" (the receiver fetches the station itself)
    pub mode: String,
    pub url: String,
    pub protocol_info: String,
}

const AAC: &[&str] = &["audio/aac", "audio/vnd.dlna.adts", "audio/x-aac", "audio/aacp", "audio/mp4"];
const MP3: &[&str] = &["audio/mpeg", "audio/mp3", "audio/x-mpeg"];

fn guess_mime(url: &str) -> &'static [&'static str] {
    let p = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if p.ends_with(".aac") || p.ends_with(".aacp") || p.contains("aac") || relay::is_hls(url) {
        AAC
    } else {
        MP3
    }
}

/// Wait until the receiver reports power on (or give up after `limit`).
fn wait_power_on(c: &receiver::Control, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if let Ok(st) = receiver::status(c) {
            if st.power == Some(true) {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(800));
    }
    false
}

pub fn play(
    device: &Device,
    relay_server: Option<&RelayServer>,
    url: &str,
    title: &str,
    art: Option<&str>,
    direct: bool,
) -> Result<PlayResult, String> {
    play_eq(device, relay_server, url, title, art, direct, None)
}

/// Like `play`, with an equalizer applied by the relay (needs ffmpeg on this computer).
pub fn play_eq(
    device: &Device,
    relay_server: Option<&RelayServer>,
    url: &str,
    title: &str,
    art: Option<&str>,
    direct: bool,
    eq: Option<relay::Equalizer>,
) -> Result<PlayResult, String> {
    let renderer = device.renderer.as_ref().ok_or("this device cannot play streams (no DLNA renderer)")?;
    let eq = eq.filter(|e| !e.is_flat() && relay::ffmpeg_available());
    let use_relay = !direct || relay::is_hls(url) || eq.is_some();
    if use_relay {
        // Start fetching the station while we talk to the receiver.
        relay::prewarm_eq(url, eq);
    }
    let key = renderer.location.clone();
    let recently_on = known()
        .lock()
        .ok()
        .and_then(|k| k.get(&key).and_then(|e| e.on_at))
        .is_some_and(|t| t.elapsed() < Duration::from_secs(120));
    if let (Some(c), false) = (&device.control, recently_on) {
        if let Ok(st) = receiver::status(c) {
            if st.power == Some(false) {
                receiver::power(c, true)?;
                wait_power_on(c, Duration::from_secs(15));
                // The network module needs a few seconds after power on.
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }
    let cached = known().lock().ok().and_then(|k| k.get(&key).and_then(|e| e.sinks.clone()));
    let sinks = match cached {
        Some(s) => s,
        None => {
            let s = renderer.sinks().unwrap_or_default();
            if !s.is_empty() {
                if let Ok(mut k) = known().lock() {
                    k.entry(key.clone()).or_default().sinks = Some(s.clone());
                }
            }
            s
        }
    };
    // The URL usually says the codec (HLS and .aac are AAC, mp3 is MP3). When it
    // does not, the relay learns it from the first bytes of the stream.
    let lower = url.to_ascii_lowercase();
    let hinted = relay::is_hls(url) || lower.contains("aac") || lower.contains("mp3") || lower.contains("mpeg");
    let wanted = if eq.is_some() {
        AAC // the equalizer sends AAC
    } else if hinted || !use_relay {
        guess_mime(url)
    } else {
        match relay::content_type(url, Duration::from_secs(3)).as_deref() {
            Some("audio/mpeg") => MP3,
            Some(_) => AAC,
            None => guess_mime(url),
        }
    };
    let (play_url, protocol_info, mode) = if use_relay {
        let server = relay_server.ok_or("the stream relay is not running")?;
        let ip = relay::local_ip_for(&renderer.ip).ok_or("cannot find this device's network address")?;
        let pi = dlna::pick_protocol(&sinks, wanted).unwrap_or_else(|| format!("http-get:*:{}:*", wanted[0]));
        let mime = pi.split(':').nth(2).map(str::to_string);
        let aac_type = mime.as_deref().filter(|m| AAC.contains(m));
        let u = match eq {
            Some(e) => server.url_for_eq(&ip, url, e, aac_type),
            None => server.url_for(&ip, url, aac_type),
        };
        (u, pi, "relay")
    } else {
        let pi = dlna::pick_protocol(&sinks, wanted).unwrap_or_else(|| format!("http-get:*:{}:*", wanted[0]));
        (url.to_string(), pi, "direct")
    };
    // While a receiver is still starting the previous station it refuses a new
    // one ("705 Transport is locked"); stopping it first frees it at once.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match renderer.set_uri(&play_url, title, &protocol_info, art) {
            Ok(()) => break,
            Err(e) if Instant::now() > deadline => return Err(e),
            Err(e) if e.contains("705") || e.to_ascii_lowercase().contains("locked") => {
                let _ = renderer.stop();
                std::thread::sleep(Duration::from_millis(400));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(1000)),
        }
    }
    if let Err(e) = renderer.play() {
        // Some receivers start on their own after SetAVTransportURI and refuse Play.
        std::thread::sleep(Duration::from_millis(500));
        renderer.play().or_else(|e2| if e2.contains("701") { Ok(()) } else { Err(format!("{e}; {e2}")) })?;
    }
    if let Ok(mut k) = known().lock() {
        k.entry(key).or_default().on_at = Some(Instant::now());
    }
    Ok(PlayResult { mode: mode.into(), url: play_url, protocol_info })
}

pub fn stop(device: &Device) -> Result<(), String> {
    device.renderer.as_ref().ok_or("no DLNA renderer")?.stop()
}
