//! Finds receivers and DLNA renderers on the local network.

use crate::dlna::{self, Renderer};
use crate::receiver::{self, Control};
use crate::ssdp;
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Device {
    pub id: String,
    pub ip: String,
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    /// Power / input / volume control, when the device speaks a known protocol.
    pub control: Option<Control>,
    /// DLNA renderer, when the device can play a stream URL.
    pub renderer: Option<Renderer>,
}

impl Device {
    pub fn can_play(&self) -> bool {
        self.renderer.as_ref().is_some_and(|r| r.av_transport.is_some())
    }
}

fn build(ip: String, renderers: &[Renderer], probe: Option<(Control, Option<String>)>, ecn_model: Option<String>) -> Option<Device> {
    let renderer = renderers
        .iter()
        .filter(|r| r.ip == ip)
        .max_by_key(|r| r.av_transport.is_some())
        .cloned();
    let (control, probed_model) = match probe {
        Some((c, m)) => (Some(c), m),
        None => (None, None),
    };
    if renderer.is_none() && control.is_none() {
        return None;
    }
    let model = renderer
        .as_ref()
        .map(|r| r.model_name.clone())
        .filter(|m| !m.is_empty())
        .or(probed_model)
        .or(ecn_model)
        .unwrap_or_default();
    let manufacturer = renderer
        .as_ref()
        .map(|r| r.manufacturer.clone())
        .filter(|m| !m.is_empty())
        .or_else(|| control.as_ref().map(|c| c.protocol.label().to_string()))
        .unwrap_or_default();
    let name = renderer
        .as_ref()
        .map(|r| r.friendly_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| if model.is_empty() { ip.clone() } else { model.clone() });
    let id = renderer
        .as_ref()
        .map(|r| r.udn.clone())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| format!("ip:{ip}"));
    Some(Device { id, ip, name, manufacturer, model, control, renderer })
}

/// Ports that receivers keep open for control: Pioneer legacy, eISCP, Pioneer/Denon telnet.
const CONTROL_PORTS: &[u16] = &[8102, 60128, 23];

/// Many older receivers (for example Pioneer VSX models) do not answer SSDP,
/// so the local /24 network is also scanned for open control ports.
pub fn scan_subnet(timeout: Duration) -> Vec<String> {
    let local = crate::relay::local_ip_for("239.255.255.250").or_else(|| crate::relay::local_ip_for("8.8.8.8"));
    let Some(Ok(me)) = local.map(|s| s.parse::<Ipv4Addr>()) else {
        return Vec::new();
    };
    if !me.is_private() {
        return Vec::new();
    }
    let o = me.octets();
    let hosts: Vec<Ipv4Addr> = (1..255u8).filter(|&h| h != o[3]).map(|h| Ipv4Addr::new(o[0], o[1], o[2], h)).collect();
    let found = Arc::new(Mutex::new(Vec::new()));
    let handles: Vec<_> = hosts
        .chunks(4)
        .map(|chunk| {
            let chunk = chunk.to_vec();
            let found = found.clone();
            thread::spawn(move || {
                for host in chunk {
                    for port in CONTROL_PORTS {
                        let addr = SocketAddr::from((host, *port));
                        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
                            if let Ok(mut f) = found.lock() {
                                f.push(host.to_string());
                            }
                            break;
                        }
                    }
                }
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    let v = found.lock().map(|f| f.clone()).unwrap_or_default();
    v
}

/// Search the network for `wait` and return every playable or controllable device.
pub fn discover(wait: Duration) -> Vec<Device> {
    let ssdp_h = thread::spawn(move || ssdp::search(&[ssdp::MEDIA_RENDERER, "urn:schemas-upnp-org:service:AVTransport:1"], wait));
    let ecn_h = thread::spawn(move || receiver::eiscp_discover(wait));
    let scan_h = thread::spawn(|| scan_subnet(Duration::from_millis(300)));
    let hits = ssdp_h.join().unwrap_or_default();
    let ecn = ecn_h.join().unwrap_or_default();
    let scanned = scan_h.join().unwrap_or_default();

    let mut locations: Vec<String> = Vec::new();
    for h in hits {
        if !locations.contains(&h.location) {
            locations.push(h.location);
        }
    }
    let describe: Vec<_> = locations
        .into_iter()
        .map(|loc| thread::spawn(move || dlna::describe(&loc).ok()))
        .collect();
    let renderers: Vec<Renderer> = describe.into_iter().filter_map(|h| h.join().ok().flatten()).collect();

    let mut ips: Vec<String> = Vec::new();
    for ip in renderers
        .iter()
        .map(|r| r.ip.clone())
        .chain(ecn.iter().map(|e| e.ip.clone()))
        .chain(scanned.into_iter())
    {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    let probes: Vec<_> = ips
        .into_iter()
        .map(|ip| {
            let has_renderer = renderers.iter().any(|r| r.ip == ip && r.av_transport.is_some());
            thread::spawn(move || {
                let probe = receiver::probe(&ip);
                // Receivers found by the port scan: look for their renderer description.
                let extra = if has_renderer || probe.is_none() { None } else { describe_by_ip(&ip) };
                (ip, probe, extra)
            })
        })
        .collect();
    let mut results = Vec::new();
    let mut all_renderers = renderers.clone();
    for h in probes {
        if let Ok((ip, probe, extra)) = h.join() {
            if let Some(r) = extra {
                all_renderers.push(r);
            }
            results.push((ip, probe));
        }
    }
    let mut devices: Vec<Device> = results
        .into_iter()
        .filter_map(|(ip, probe)| {
            let ecn_model = ecn.iter().find(|e| e.ip == ip).map(|e| e.model.clone());
            build(ip, &all_renderers, probe, ecn_model)
        })
        .collect();
    // Receivers with control first, then by name.
    devices.sort_by(|a, b| b.control.is_some().cmp(&a.control.is_some()).then(a.name.cmp(&b.name)));
    devices
}

/// Well-known description URLs, for adding a device by IP when SSDP is blocked.
const DESCRIPTION_PATHS: &[&str] = &[
    ":8080/description.xml",
    ":8080/description",
    ":49154/MediaRenderer/desc.xml",
    ":60006/upnp/desc/aios_device/aios_device.xml",
    ":8888/description.xml",
    ":1400/xml/device_description.xml",
];

fn describe_by_ip(ip: &str) -> Option<Renderer> {
    DESCRIPTION_PATHS.iter().find_map(|p| {
        dlna::describe(&format!("http://{ip}{p}"))
            .ok()
            .filter(|r| r.av_transport.is_some())
    })
}

/// Inspect one IP address (manual entry or a remembered device).
pub fn probe_ip(ip: &str) -> Option<Device> {
    let ip_owned = ip.to_string();
    let probe_h = thread::spawn(move || receiver::probe(&ip_owned));
    let mut renderers: Vec<Renderer> = describe_by_ip(ip).into_iter().collect();
    if renderers.is_empty() {
        renderers = ssdp::search(&[ssdp::MEDIA_RENDERER], Duration::from_millis(1500))
            .into_iter()
            .filter(|h| h.ip.to_string() == ip)
            .filter_map(|h| dlna::describe(&h.location).ok())
            .collect();
    }
    let probe = probe_h.join().ok().flatten();
    build(ip.to_string(), &renderers, probe, None)
}
