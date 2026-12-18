//! SSDP (UPnP) discovery.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const MEDIA_RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";

#[derive(Debug, Clone)]
pub struct Hit {
    pub ip: IpAddr,
    pub location: String,
    pub st: String,
    pub server: String,
    pub usn: String,
}

/// Send M-SEARCH for each target and collect answers for `wait`.
pub fn search(targets: &[&str], wait: Duration) -> Vec<Hit> {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = sock.set_multicast_ttl_v4(2);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let dest: SocketAddr = "239.255.255.250:1900".parse().expect("valid address");
    for round in 0..2 {
        for st in targets {
            let msg = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\nUSER-AGENT: Radio/0.1 UPnP/1.1\r\n\r\n"
            );
            let _ = sock.send_to(msg.as_bytes(), dest);
        }
        if round == 0 {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    let deadline = Instant::now() + wait;
    let mut hits: Vec<Hit> = Vec::new();
    let mut buf = [0u8; 4096];
    while Instant::now() < deadline {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        if let Some(hit) = parse(&buf[..n], from.ip()) {
            if !hits.iter().any(|h| h.location == hit.location) {
                hits.push(hit);
            }
        }
    }
    hits
}

fn parse(data: &[u8], ip: IpAddr) -> Option<Hit> {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.lines();
    let first = lines.next()?;
    if !first.contains("200") && !first.starts_with("NOTIFY") {
        return None;
    }
    let mut hit = Hit { ip, location: String::new(), st: String::new(), server: String::new(), usn: String::new() };
    for line in lines {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "location" => hit.location = v,
            "st" | "nt" => hit.st = v,
            "server" => hit.server = v,
            "usn" => hit.usn = v,
            _ => {}
        }
    }
    if hit.location.is_empty() {
        None
    } else {
        Some(hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_response() {
        let r = b"HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLOCATION: http://10.0.0.190:8080/description.xml\r\nST: urn:schemas-upnp-org:device:MediaRenderer:1\r\nUSN: uuid:x::urn\r\n\r\n";
        let h = parse(r, "10.0.0.190".parse().unwrap()).unwrap();
        assert_eq!(h.location, "http://10.0.0.190:8080/description.xml");
        assert!(h.st.ends_with("MediaRenderer:1"));
    }
}
