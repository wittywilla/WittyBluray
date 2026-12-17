// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The calls real discs make, as they arrive after the sandbox has rewritten the class (Go
//! `bdj/platform_test.go`).

use std::time::{Duration, Instant};

use super::bdj::{bdjo, disc_with, java_for_test, recording, testdata, wait_for};
use crate::bdj::{Host, jdk_classes};
use crate::synth::TempDir;

/// Each check reports through a register (see java/testxlet/p).
#[test]
fn platform_calls() {
    let Some(j) = java_for_test() else { return };
    let Some(td) = disc_with("platform.jar", bdjo("p.PlatformXlet", &[])) else { return };
    let obj = td.disc.bdj_object("00000").unwrap();
    let persist = TempDir::new();
    let (o, seen, _cache, _work) = recording(j, persist.path().to_path_buf(), None);
    let h = Host::start(&td.disc, o).unwrap();
    h.start_title(0xffff, &obj);
    let got = |k: &str| {
        let s = seen.lock().unwrap();
        assert!(s.failed.is_empty(), "the application failed: {:?}", s.failed);
        s.gpr.get(k).cloned().unwrap_or_default()
    };
    let end = Instant::now() + Duration::from_secs(60);
    while got("299") != "1" {
        assert!(Instant::now() < end, "the checks did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300)); // the log lines arrive on their own pipe
    {
        let s = seen.lock().unwrap();
        let mut n = 300;
        while let Some(v) = s.gpr.get(&n.to_string()) {
            if v != "1" {
                let line = s.logs.iter().find(|l| l.starts_with(&format!("check {n} "))).cloned().unwrap_or_default();
                panic!("failed: {line}");
            }
            n += 1;
        }
        assert!(n >= 320, "only {} checks ran", n - 300);
    }
    // What it drew straight to the screen reaches the picture without a repaint.
    assert!(wait_for(Duration::from_secs(10), || h.pixel(120, 120) == (255, 0, 255, 255)), "direct drawing did not reach the picture");
    // Ending the title ends the application, and takes its picture away.
    h.send("stopapps");
    assert!(wait_for(Duration::from_secs(10), || got("298") == "1"), "destroyXlet was not called");
    assert!(wait_for(Duration::from_secs(10), || h.pixel(120, 120).3 == 0), "the ended application's picture stayed on screen");
}

/// The diagnostic names what a disc reaches for and the sandbox will not give it.
#[test]
fn refused_classes() {
    let Some(j) = java_for_test() else { return };
    let Ok(jar) = std::fs::read(testdata("attack.jar")) else {
        eprintln!("test application not built");
        return;
    };
    let names = jdk_classes(&jar).unwrap();
    let cache = TempDir::new();
    let refused = j.refused(cache.path(), &names).unwrap();
    let has = |c: &str| refused.iter().any(|r| r == c);
    assert!(
        names.iter().any(|n| n == "java/lang/ProcessBuilder") && has("java/lang/ProcessBuilder") && has("java/rmi/Naming"),
        "should be refused: {refused:?}"
    );
    assert!(
        !(has("java/lang/String") || has("java/io/File") || has("javax/xml/parsers/SAXParser")),
        "should be allowed or replaced: {refused:?}"
    );
}
