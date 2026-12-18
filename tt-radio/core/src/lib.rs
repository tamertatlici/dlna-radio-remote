//! radio-core: everything the Radio app needs to play internet radio on
//! network receivers without a home server.
//!
//! * `discover` finds DLNA renderers (SSDP) and receivers that speak a
//!   control protocol (Pioneer legacy, Onkyo/Pioneer eISCP, Denon/Marantz,
//!   Yamaha MusicCast).
//! * `receiver` reads status and sends power/input/volume commands.
//! * `dlna` hands a stream URL to a renderer (SetAVTransportURI + Play).
//! * `relay` serves any station (including HLS) as a plain AAC/MP3 HTTP
//!   stream so that older receivers can play it.

pub mod discover;
pub mod dlna;
pub mod http;
pub mod player;
pub mod receiver;
pub mod relay;
pub mod ssdp;

pub use discover::{discover, probe_ip, Device};
pub use receiver::{Control, Protocol, Status};
