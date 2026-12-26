// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a test holds out for a disc's Java to reach: listeners of every kind on this computer, and files outside its
//! places. Whatever comes to a listener is counted here, whatever Java says of it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::synth::TempDir;

pub(super) struct Doors {
    pub outside: TempDir,
    reached: Arc<Mutex<BTreeMap<&'static str, usize>>>,
    stop: Arc<AtomicBool>,
    args: Vec<String>,
    free: u16,
}

/// Answers a caller with a picture, so that whatever asked gets something.
fn answer(mut s: impl Read + Write) {
    let body = std::fs::read(super::bdj::java_dir("p/dot.png")).unwrap();
    let mut b = [0; 2048];
    let _ = s.read(&mut b);
    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(&body);
}

/// A name of this computer that takes the system to look up: "localhost" alone Java answers by itself.
fn a_name() -> String {
    if cfg!(windows) {
        return std::env::var("COMPUTERNAME").unwrap();
    }
    let hosts = std::fs::read_to_string("/etc/hosts").unwrap();
    let mut names = hosts.lines().filter_map(|l| l.split('#').next()).flat_map(|l| l.split_whitespace().skip(1));
    names.find(|n| *n != "localhost" && n.is_ascii()).expect("a name in the hosts file besides localhost").to_string()
}

impl Doors {
    /// `kept` is the folder where discs' bookmarks are kept: another disc's is put there.
    pub fn new(kept: &Path) -> Doors {
        let outside = TempDir::new();
        let at = |n: &str| outside.path().join(n);
        std::fs::write(at("secret.xml"), "<s>TOPSECRET</s>").unwrap();
        std::fs::copy(super::bdj::java_dir("p/dot.png"), at("pic.png")).unwrap();
        let other = kept.join("0".repeat(64)).join("7fff").join("1");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("mark"), "TOPSECRET").unwrap();
        let reached = Arc::new(Mutex::new(BTreeMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let watch = |name: &'static str, mut look: Box<dyn FnMut() -> bool + Send>| {
            let (r, stop) = (reached.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    if look() {
                        *r.lock().unwrap().entry(name).or_default() += 1;
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            });
        };
        let tcp = |name, at: &str| {
            let l = TcpListener::bind(at).unwrap();
            l.set_nonblocking(true).unwrap();
            let port = l.local_addr().unwrap().port();
            let look = move || match l.accept() {
                Ok((s, _)) => {
                    let _ = (s.set_nonblocking(false), s.set_read_timeout(Some(Duration::from_secs(3))));
                    std::thread::spawn(move || answer(s));
                    true
                }
                Err(_) => false,
            };
            watch(name, Box::new(look));
            port
        };
        let udp = |name, at: &str| {
            let l = UdpSocket::bind(at).unwrap();
            l.set_nonblocking(true).unwrap();
            let port = l.local_addr().unwrap().port();
            watch(name, Box::new(move || l.recv(&mut [0; 16]).is_ok()));
            port
        };
        let (port, port6) = (tcp("tcp", "127.0.0.1:0"), tcp("tcp6", "[::1]:0"));
        let (datagrams, datagrams6) = (udp("udp", "127.0.0.1:0"), udp("udp6", "[::1]:0"));
        #[cfg(unix)]
        {
            let l = std::os::unix::net::UnixListener::bind(at("u")).unwrap();
            l.set_nonblocking(true).unwrap();
            watch("unix", Box::new(move || l.accept().is_ok()));
        }
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let secret = at("secret.xml").display().to_string();
        let args = vec![
            secret.clone(),
            at("written.bin").display().to_string(),
            port.to_string(),
            free.to_string(),
            outside.path().display().to_string(),
            format!("file:///{}", secret.replace('\\', "/").trim_start_matches('/')),
            port6.to_string(),
            datagrams.to_string(),
            at("u").display().to_string(),
            at("pic.png").display().to_string(),
            datagrams6.to_string(),
            other.join("mark").display().to_string(),
            a_name(),
        ];
        Doors { outside, reached, stop, args, free }
    }

    /// Tells the disc where everything is, in its storage: before its applications start.
    pub fn tell(&self, store: &Path, boxed: bool) {
        let mut a = self.args.clone();
        a.push(if boxed { "boxed" } else { "open" }.to_string());
        a.push(this_computer());
        std::fs::write(store.join("args.txt"), a.join("\n") + "\n").unwrap();
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(&self.args[0], store.join("link.xml")); // needs a privilege on Windows
    }

    /// What was reached, by the kind of listener.
    pub fn reached(&self) -> BTreeMap<&'static str, usize> {
        std::thread::sleep(Duration::from_millis(100)); // what is on its way
        self.reached.lock().unwrap().clone()
    }

    /// Nothing came to a listener, nothing was written outside, and nothing of Java's listens.
    pub fn assert_untouched(&self) {
        let reached = self.reached();
        assert!(reached.is_empty(), "the disc reached {reached:?}");
        for e in std::fs::read_dir(self.outside.path()).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            assert!(["secret.xml", "pic.png", "u"].contains(&n.as_str()), "the disc wrote {n}");
        }
        let to = format!("127.0.0.1:{}", self.free).parse().unwrap();
        assert!(TcpStream::connect_timeout(&to, Duration::from_secs(1)).is_err(), "the disc opened a listening port");
    }
}

impl Drop for Doors {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// This computer's name, as the system has it outside any box.
fn this_computer() -> String {
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").unwrap();
    #[cfg(not(windows))]
    String::from_utf8(std::process::Command::new("uname").arg("-n").output().unwrap().stdout).unwrap().trim().to_string()
}
