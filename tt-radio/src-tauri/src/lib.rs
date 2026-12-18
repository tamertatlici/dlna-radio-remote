//! Tauri commands that connect the web interface to radio-core.

use radio_core::player::{self, PlayResult};
use radio_core::relay::RelayServer;
use radio_core::{discover, probe_ip, receiver, Device, Status};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct AppState {
    relay: Mutex<Option<Arc<RelayServer>>>,
    devices: Mutex<Vec<Device>>,
}

type State<'a> = tauri::State<'a, Arc<AppState>>;

impl AppState {
    fn relay(&self) -> Result<Arc<RelayServer>, String> {
        let mut guard = self.relay.lock().map_err(|e| e.to_string())?;
        if let Some(r) = guard.as_ref() {
            return Ok(r.clone());
        }
        let r = RelayServer::start(0)?;
        *guard = Some(r.clone());
        Ok(r)
    }

    /// Adds what a scan found to what we knew. A device that missed one scan is
    /// kept, and a device is never downgraded (a busy receiver may skip the
    /// control port once).
    fn merge(&self, found: &[Device]) -> Vec<Device> {
        let mut l = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        for f in found {
            match l.iter_mut().find(|x| x.ip == f.ip) {
                Some(k) => {
                    let (c, r) = (f.control.clone().or(k.control.clone()), f.renderer.clone().or(k.renderer.clone()));
                    *k = f.clone();
                    k.control = c;
                    k.renderer = r;
                }
                None => l.push(f.clone()),
            }
        }
        l.sort_by_key(|d| (d.control.is_none(), d.name.clone()));
        l.clone()
    }

    fn remember(&self, d: &Device) {
        self.merge(std::slice::from_ref(d));
    }

    fn device(&self, ip: &str) -> Result<Device, String> {
        let cached = self.devices.lock().ok().and_then(|l| l.iter().find(|d| d.ip == ip).cloned());
        if let Some(d) = cached.as_ref().filter(|d| d.control.is_some() && d.renderer.is_some()) {
            return Ok(d.clone());
        }
        match probe_ip(ip) {
            Some(d) => Ok(self.merge(std::slice::from_ref(&d)).into_iter().find(|x| x.ip == ip).unwrap_or(d)),
            None => cached.ok_or_else(|| format!("No receiver answered at {ip}. Check that it is on and on the same Wi-Fi.")),
        }
    }
}

async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn discover_devices(state: State<'_>) -> Result<Vec<Device>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let found = discover(Duration::from_secs(3));
        Ok(st.merge(&found))
    })
    .await
}

#[tauri::command]
async fn add_device(state: State<'_>, ip: String) -> Result<Device, String> {
    let st = state.inner().clone();
    blocking(move || {
        let ip = ip.trim().to_string();
        let d = probe_ip(&ip).ok_or_else(|| format!("No receiver or speaker answered at {ip}."))?;
        st.remember(&d);
        Ok(d)
    })
    .await
}

#[tauri::command]
async fn device_status(state: State<'_>, ip: String) -> Result<Status, String> {
    let st = state.inner().clone();
    blocking(move || {
        let d = st.device(&ip)?;
        let c = d.control.ok_or("This device has no remote control protocol.")?;
        receiver::status(&c)
    })
    .await
}

#[tauri::command]
async fn device_power(state: State<'_>, ip: String, on: bool) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        let d = st.device(&ip)?;
        let c = d.control.ok_or("This device cannot be switched on remotely.")?;
        receiver::power(&c, on)
    })
    .await
}

#[tauri::command]
async fn device_volume(state: State<'_>, ip: String, up: bool) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        let d = st.device(&ip)?;
        let c = d.control.ok_or("Use the volume on the device itself.")?;
        receiver::volume_step(&c, up)
    })
    .await
}

#[tauri::command]
async fn play_on_device(
    state: State<'_>,
    ip: String,
    url: String,
    title: String,
    logo: Option<String>,
    direct: Option<bool>,
) -> Result<PlayResult, String> {
    let st = state.inner().clone();
    blocking(move || {
        let d = st.device(&ip)?;
        let relay = st.relay()?;
        player::play(&d, Some(&relay), &url, &title, logo.as_deref(), direct.unwrap_or(false))
    })
    .await
}

#[tauri::command]
async fn stop_device(state: State<'_>, ip: String) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        let d = st.device(&ip)?;
        player::stop(&d)
    })
    .await
}

/// Local relay address the phone's own player can use. It turns HLS into a
/// plain audio stream, so playback does not depend on the station's CORS setup.
#[tauri::command]
async fn phone_stream_url(state: State<'_>, url: String) -> Result<String, String> {
    let st = state.inner().clone();
    blocking(move || {
        let relay = st.relay()?;
        Ok(relay.url_for("127.0.0.1", &url, None))
    })
    .await
}

/// Song title the station announced most recently while it was being relayed.
#[tauri::command]
fn known_devices(state: State<'_>) -> Vec<Device> {
    state.devices.lock().map(|l| l.clone()).unwrap_or_default()
}

#[tauri::command]
fn now_playing(url: String) -> Option<String> {
    radio_core::relay::now_playing(&url)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(Arc::new(AppState::default()))
        .invoke_handler(tauri::generate_handler![
            discover_devices,
            add_device,
            device_status,
            device_power,
            device_volume,
            play_on_device,
            stop_device,
            phone_stream_url,
            now_playing,
            known_devices
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Radio app");
}
