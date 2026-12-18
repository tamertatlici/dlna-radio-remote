//! Command line tool for testing radio-core on a computer.
//!
//!   radioctl discover [seconds]
//!   radioctl probe <ip>
//!   radioctl status <ip>
//!   radioctl sinks <ip>
//!   radioctl relay [port]
//!   radioctl relay-test <station-url> <seconds> <out-file>
//!   radioctl play <ip> <station-url> [title] --yes
//!   radioctl stop <ip> --yes

use radio_core::relay::{self, RelayServer, Sink};
use radio_core::{discover, player, probe_ip, receiver};
use std::fs::File;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn usage() -> ! {
    eprintln!("usage: radioctl discover [s] | probe <ip> | status <ip> | sinks <ip> | relay [port] | relay-test <url> <s> <file> | play <ip> <url> [title] --yes | stop <ip> --yes");
    std::process::exit(2)
}

struct FileSink {
    f: File,
    until: Instant,
    ct: Option<String>,
    bytes: usize,
}

impl Sink for FileSink {
    fn headers(&mut self, ct: &str) -> std::io::Result<()> {
        self.ct = Some(ct.to_string());
        Ok(())
    }
    fn data(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.f.write_all(b)?;
        self.bytes += b.len();
        if Instant::now() > self.until {
            return Err(std::io::Error::other("time limit reached"));
        }
        Ok(())
    }
}

fn json<T: serde::Serialize>(v: &T) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let arg = |i: usize| a.get(i).cloned().unwrap_or_else(|| usage());
    let confirmed = a.iter().any(|x| x == "--yes");
    match a.get(1).map(String::as_str) {
        Some("discover") => {
            let s = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(3);
            let t = Instant::now();
            let d = discover(Duration::from_secs(s));
            json(&d);
            eprintln!("{} device(s) in {:.1}s", d.len(), t.elapsed().as_secs_f32());
        }
        Some("probe") => match probe_ip(&arg(2)) {
            Some(d) => json(&d),
            None => {
                eprintln!("nothing found at {}", arg(2));
                std::process::exit(1)
            }
        },
        Some("status") => {
            let d = probe_ip(&arg(2)).unwrap_or_else(|| usage());
            let c = d.control.unwrap_or_else(|| {
                eprintln!("no control protocol");
                std::process::exit(1)
            });
            match receiver::status(&c) {
                Ok(s) => json(&s),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            }
        }
        Some("sinks") => {
            let d = probe_ip(&arg(2)).unwrap_or_else(|| usage());
            match d.renderer.map(|r| r.sinks()) {
                Some(Ok(s)) => s.iter().for_each(|x| println!("{x}")),
                Some(Err(e)) => eprintln!("{e}"),
                None => eprintln!("no renderer"),
            }
        }
        Some("relay") => {
            let port = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(0);
            let r = RelayServer::start(port).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            eprintln!("relay listening on port {}", r.port());
            loop {
                std::thread::park();
            }
        }
        Some("relay-test") => {
            let url = arg(2);
            let secs: u64 = arg(3).parse().unwrap_or(10);
            let mut sink = FileSink { f: File::create(arg(4)).expect("create file"), until: Instant::now() + Duration::from_secs(secs), ct: None, bytes: 0 };
            let stop = AtomicBool::new(false);
            let r = relay::pump(&url, &mut sink, &stop);
            println!(
                "{{\"content_type\":{:?},\"bytes\":{},\"result\":{:?},\"title\":{:?}}}",
                sink.ct.unwrap_or_default(),
                sink.bytes,
                r.err().unwrap_or_else(|| "ok".into()),
                relay::now_playing(&url).unwrap_or_default()
            );
        }
        Some("play") => {
            if !confirmed {
                eprintln!("refusing to play without --yes");
                std::process::exit(2)
            }
            let d = probe_ip(&arg(2)).unwrap_or_else(|| usage());
            let r = RelayServer::start(0).expect("relay");
            let title = a.get(4).filter(|x| *x != "--yes").cloned().unwrap_or_else(|| "Radio".into());
            match player::play(&d, Some(&r), &arg(3), &title, None, false) {
                Ok(res) => {
                    json(&res);
                    eprintln!("playing; keep this process running for the relay (Ctrl+C to quit)");
                    loop {
                        std::thread::park();
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            }
        }
        Some("stop") => {
            if !confirmed {
                eprintln!("refusing without --yes");
                std::process::exit(2)
            }
            let d = probe_ip(&arg(2)).unwrap_or_else(|| usage());
            if let Err(e) = player::stop(&d) {
                eprintln!("{e}");
                std::process::exit(1)
            }
        }
        _ => usage(),
    }
}
