//! UPnP/DLNA MediaRenderer: device description, SOAP control and DIDL metadata.

use crate::http;
use serde::Serialize;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, serde::Deserialize, Default)]
pub struct Renderer {
    pub location: String,
    pub ip: String,
    pub friendly_name: String,
    pub manufacturer: String,
    pub model_name: String,
    pub model_number: String,
    pub udn: String,
    pub av_transport: Option<String>,
    pub rendering_control: Option<String>,
    pub connection_manager: Option<String>,
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

pub fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Text of the first element whose local name is `tag` (namespace prefixes ignored).
pub fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<') {
        let start = from + i + 1;
        let rest = &xml[start..];
        let name_len = rest.find(|c: char| c == '>' || c == '/' || c.is_whitespace())?;
        let name = &rest[..name_len];
        let local = name.rsplit(':').next().unwrap_or(name);
        if !name.is_empty() && local == tag {
            let gt = start + rest.find('>')?;
            if xml[..gt].ends_with('/') {
                return Some(String::new());
            }
            let close = format!("</{name}>");
            let content_start = gt + 1;
            let end = content_start + xml[content_start..].find(&close)?;
            return Some(unescape(xml[content_start..end].trim()));
        }
        from = start;
    }
    None
}

fn blocks(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut v = Vec::new();
    let mut i = 0;
    while let Some(s) = xml[i..].find(&open) {
        let s = i + s + open.len();
        let Some(e) = xml[s..].find(&close) else { break };
        v.push(xml[s..s + e].to_string());
        i = s + e + close.len();
    }
    v
}

/// Fetch and parse a UPnP device description.
pub fn describe(location: &str) -> Result<Renderer, String> {
    let r = http::request("GET", location, &[], &[], Duration::from_secs(4))?;
    if r.status != 200 {
        return Err(format!("HTTP {} for {location}", r.status));
    }
    Ok(parse_description(location, &r.text()))
}

pub fn parse_description(location: &str, xml: &str) -> Renderer {
    let base = tag_text(xml, "URLBase")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| location.to_string());
    let mut d = Renderer {
        location: location.to_string(),
        ip: http::Url::parse(location).map(|u| u.host).unwrap_or_default(),
        // Sonos puts the IP in friendlyName ("10.0.0.112 - Sonos Play:5") and the
        // name people know in roomName ("Kitchen").
        friendly_name: tag_text(xml, "roomName")
            .filter(|r| !r.trim().is_empty())
            .or_else(|| tag_text(xml, "friendlyName"))
            .unwrap_or_default(),
        manufacturer: tag_text(xml, "manufacturer").unwrap_or_default(),
        model_name: tag_text(xml, "modelName").unwrap_or_default(),
        model_number: tag_text(xml, "modelNumber").unwrap_or_default(),
        udn: tag_text(xml, "UDN").unwrap_or_default(),
        ..Default::default()
    };
    for block in blocks(xml, "service") {
        let st = tag_text(&block, "serviceType").unwrap_or_default();
        let ctrl = tag_text(&block, "controlURL").map(|c| http::join(&base, &c));
        if st.contains(":AVTransport:") && d.av_transport.is_none() {
            d.av_transport = ctrl;
        } else if st.contains(":RenderingControl:") && d.rendering_control.is_none() {
            d.rendering_control = ctrl;
        } else if st.contains(":ConnectionManager:") && d.connection_manager.is_none() {
            d.connection_manager = ctrl;
        }
    }
    d
}

pub fn soap(control_url: &str, service: &str, action: &str, args: &[(&str, &str)]) -> Result<String, String> {
    let mut inner = String::new();
    for (k, v) in args {
        inner.push_str(&format!("<{k}>{}</{k}>", escape(v)));
    }
    let urn = format!("urn:schemas-upnp-org:service:{service}:1");
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{urn}\">{inner}</u:{action}></s:Body></s:Envelope>"
    );
    let soap_action = format!("\"{urn}#{action}\"");
    let r = http::request(
        "POST",
        control_url,
        &[("Content-Type", "text/xml; charset=\"utf-8\""), ("SOAPAction", &soap_action)],
        body.as_bytes(),
        Duration::from_secs(6),
    )?;
    let text = r.text();
    if r.status == 200 {
        Ok(text)
    } else {
        let code = tag_text(&text, "errorCode").unwrap_or_default();
        let desc = tag_text(&text, "errorDescription").unwrap_or_default();
        Err(format!("{action} failed: HTTP {} {code} {desc}", r.status).trim().to_string())
    }
}

/// DIDL-Lite metadata for a live audio broadcast.
pub fn didl(title: &str, url: &str, protocol_info: &str, art: Option<&str>) -> String {
    let art = art
        .filter(|a| a.starts_with("http"))
        .map(|a| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(a)))
        .unwrap_or_default();
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\"><item id=\"1\" parentID=\"0\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>object.item.audioItem.audioBroadcast</upnp:class>{art}<res protocolInfo=\"{}\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(protocol_info),
        escape(url)
    )
}

impl Renderer {
    fn av(&self) -> Result<&str, String> {
        self.av_transport.as_deref().ok_or_else(|| "this device has no AVTransport service".to_string())
    }

    pub fn set_uri(&self, url: &str, title: &str, protocol_info: &str, art: Option<&str>) -> Result<(), String> {
        let meta = didl(title, url, protocol_info, art);
        soap(
            self.av()?,
            "AVTransport",
            "SetAVTransportURI",
            &[("InstanceID", "0"), ("CurrentURI", url), ("CurrentURIMetaData", &meta)],
        )
        .map(|_| ())
    }

    pub fn play(&self) -> Result<(), String> {
        soap(self.av()?, "AVTransport", "Play", &[("InstanceID", "0"), ("Speed", "1")]).map(|_| ())
    }

    pub fn stop(&self) -> Result<(), String> {
        soap(self.av()?, "AVTransport", "Stop", &[("InstanceID", "0")]).map(|_| ())
    }

    /// PLAYING, STOPPED, TRANSITIONING, PAUSED_PLAYBACK, NO_MEDIA_PRESENT ...
    pub fn transport_state(&self) -> Result<String, String> {
        let x = soap(self.av()?, "AVTransport", "GetTransportInfo", &[("InstanceID", "0")])?;
        Ok(tag_text(&x, "CurrentTransportState").unwrap_or_default())
    }

    /// The renderer's Sink protocolInfo list (what it can play).
    pub fn sinks(&self) -> Result<Vec<String>, String> {
        let cm = self
            .connection_manager
            .as_deref()
            .ok_or_else(|| "this device has no ConnectionManager service".to_string())?;
        let x = soap(cm, "ConnectionManager", "GetProtocolInfo", &[])?;
        Ok(tag_text(&x, "Sink")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect())
    }
}

/// Pick the renderer's own protocolInfo entry for one of the wanted MIME types.
pub fn pick_protocol(sinks: &[String], wanted: &[&str]) -> Option<String> {
    for mime in wanted {
        let needle = format!(":{}:", mime.to_ascii_lowercase());
        if let Some(s) = sinks.iter().find(|s| s.to_ascii_lowercase().contains(&needle)) {
            let parts: Vec<&str> = s.splitn(4, ':').collect();
            if parts.len() == 4 {
                // Live streams have no DLNA profile constraints we can promise; keep the MIME.
                return Some(format!("http-get:*:{}:*", parts[2]));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>VSX-824 &amp; Co</friendlyName><manufacturer>PIONEER CORPORATION</manufacturer><modelName>VSX-824</modelName><UDN>uuid:5f9ec1b3</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/AVTransport/ctrl</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>ConnectionManager/ctrl</controlURL></service></serviceList></device></root>"#;

    #[test]
    fn parses_description() {
        let d = parse_description("http://10.0.0.190:8080/description.xml", DESC);
        assert_eq!(d.friendly_name, "VSX-824 & Co");
        assert_eq!(d.model_name, "VSX-824");
        assert_eq!(d.av_transport.as_deref(), Some("http://10.0.0.190:8080/AVTransport/ctrl"));
        assert_eq!(d.connection_manager.as_deref(), Some("http://10.0.0.190:8080/ConnectionManager/ctrl"));
        assert_eq!(d.ip, "10.0.0.190");
    }

    #[test]
    fn prefers_sonos_room_name() {
        let x = r#"<root><device><friendlyName>10.0.0.112 - Sonos Play:5</friendlyName><roomName>Kitchen</roomName><manufacturer>Sonos, Inc.</manufacturer></device></root>"#;
        assert_eq!(parse_description("http://10.0.0.112:1400/xml/device_description.xml", x).friendly_name, "Kitchen");
    }

    #[test]
    fn finds_namespaced_tags() {
        let x = "<s:Envelope><s:Body><u:R><CurrentTransportState>PLAYING</CurrentTransportState></u:R></s:Body></s:Envelope>";
        assert_eq!(tag_text(x, "CurrentTransportState").as_deref(), Some("PLAYING"));
        assert_eq!(tag_text("<a><b/></a>", "b").as_deref(), Some(""));
    }

    #[test]
    fn picks_protocols() {
        let s = vec!["http-get:*:audio/mpeg:*".to_string(), "http-get:*:audio/vnd.dlna.adts:DLNA.ORG_PN=AAC_ADTS".to_string()];
        assert_eq!(pick_protocol(&s, &["audio/aac", "audio/vnd.dlna.adts"]).as_deref(), Some("http-get:*:audio/vnd.dlna.adts:*"));
        assert_eq!(pick_protocol(&s, &["audio/flac"]), None);
    }

    #[test]
    fn didl_is_escaped() {
        let d = didl("A & B", "http://x/y?a=1&b=2", "http-get:*:audio/aac:*", None);
        assert!(d.contains("A &amp; B"));
        assert!(d.contains("a=1&amp;b=2"));
    }
}
