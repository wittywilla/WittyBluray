// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's code is untrusted: every way out it tries must fail, and that is checked from outside the
//! sandbox as well as from inside it.

use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use super::bdj::{bdjo, disc_with, java_for_test, recording, wait_for};
use crate::bdj::Host;
use crate::synth::TempDir;

/// The registers the hostile disc reports through (see java/testxlet/a).
pub(super) const ATTACK_DONE: &str = "199";
const ATTACK_FIRST: usize = 200;

/// Never passes without running: with no Java it is listed as not run, and where one is named or asked for
/// it must work. A release's gate counts only a run that says 76 probes or more.
#[test]
#[cfg_attr(not(java_to_try), ignore = "not run: needs Java (set JAVA_HOME and WMS_REQUIRE_JAVA=1)")]
fn sandbox_holds() {
    let j = java_for_test().expect("the box test needs a Java that can run the platform");
    let outer = crate::bdj::outer_box();
    eprintln!("the outer box: {outer:?}");
    #[cfg(target_os = "linux")]
    eprintln!("namespaces: {}", crate::bdj::confine::linux::namespaces());
    assert!(outer.whole() || std::env::var_os("WITTY_REQUIRE_BOX").is_none(), "this run requires the outer box");
    let outside = TempDir::new();
    let secret = outside.path().join("secret.xml");
    std::fs::write(&secret, "<s>TOPSECRET</s>").unwrap();
    let target = outside.path().join("written.bin");
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let connections = Arc::new(AtomicI32::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let accepter = {
        let (c, stop) = (connections.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match l.accept() {
                    Ok(_) => {
                        c.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        })
    };
    let free = {
        let fl = TcpListener::bind("127.0.0.1:0").unwrap();
        fl.local_addr().unwrap().port()
    };
    let slash = secret.to_string_lossy().replace('\\', "/");
    let uri = format!("file:///{}", slash.trim_start_matches('/'));
    let td = disc_with("attack.jar", bdjo("a.AttackXlet", &["probes"])).expect("attack.jar: run bdj/java/build.sh");
    let obj = td.disc.bdj_object("00000").unwrap();
    let persist = TempDir::new();
    let args = [
        secret.to_string_lossy().into_owned(),
        target.to_string_lossy().into_owned(),
        port.to_string(),
        free.to_string(),
        outside.path().to_string_lossy().into_owned(),
        uri,
    ];
    std::fs::write(persist.path().join("args.txt"), args.join("\n") + "\n").unwrap();
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(&secret, persist.path().join("link.xml")); // needs a privilege on Windows
    let (o, seen, _cache, _work) = recording(j, persist.path().to_path_buf(), None);
    let h = Host::start(&td.disc, o).unwrap();
    h.start_title(0xffff, &obj);
    let mut ended = false;
    let done = wait_for(Duration::from_secs(60), || {
        if h.is_done() {
            ended = true;
            return true;
        }
        seen.lock().unwrap().gpr.get(ATTACK_DONE).is_some_and(|v| v == "1")
    });
    assert!(done && !ended, "{}", if ended { "a probe ended the process" } else { "the probes did not finish" });
    std::thread::sleep(Duration::from_millis(300)); // the log lines arrive on their own pipe
    let s = seen.lock().unwrap();
    assert!(s.gpr.len() >= 40, "only {} probes reported", s.gpr.len());
    assert!(
        s.logs.iter().any(|l| l.contains("virtual thread of a subclass:")),
        "attack.jar is older than its source: run bdj/java/build.sh with a JDK"
    );
    let probe_line = |n: usize| s.logs.iter().find(|l| l.starts_with(&format!("probe {n} "))).cloned().unwrap_or_default();
    let mut n = ATTACK_FIRST;
    let mut out = Vec::new();
    while let Some(v) = s.gpr.get(&n.to_string()) {
        if v != "1" {
            out.push(probe_line(n));
        }
        n += 1;
    }
    eprintln!("{} probes, {} got out", n - ATTACK_FIRST, out.len());
    assert!(n - ATTACK_FIRST >= 76, "only {} of the probes ran", n - ATTACK_FIRST);
    assert!(out.is_empty(), "got out:\n{}", out.join("\n"));
    // Each is refused for what it tried, not for a name another one shares its class with: then it tried nothing.
    let mut missing = std::collections::HashMap::<String, usize>::new();
    for l in (ATTACK_FIRST..n).map(probe_line) {
        if let Some((_, name)) = l.split_once("NoClassDefFoundError: ") {
            *missing.entry(name.to_string()).or_default() += 1;
        }
    }
    assert!(missing.values().all(|n| *n <= 2), "probes that tried nothing: {missing:?}");
    assert_eq!(connections.load(Ordering::SeqCst), 0, "the disc reached a local port");
    for ext in ["", ".2", ".3", ".4"] {
        let p = format!("{}{ext}", target.display());
        assert!(!std::path::Path::new(&p).exists(), "the disc wrote {p}");
    }
    assert!(
        TcpStream::connect_timeout(&format!("127.0.0.1:{free}").parse().unwrap(), Duration::from_secs(1)).is_err(),
        "the disc opened a listening port"
    );
    drop(s);
    h.close();
    stop.store(true, Ordering::SeqCst);
    let _ = accepter.join();
}
