// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's code that tries to take the machine over: the process ends when
//! it passes a limit, and what only wastes the disc's own time leaves the host answering.

use std::time::{Duration, Instant};

use super::attack::ATTACK_DONE;
use super::bdj::{Shared, TestDisc, bdjo, disc_with, java_for_test, recording, wait_for};
use crate::bdj::{Host, Limits};
use crate::synth::TempDir;

/// The hostile disc running in one of its modes.
pub(super) struct Hostile {
    pub host: Host,
    pub seen: Shared,
    /// The disc's storage in this session.
    pub store: std::path::PathBuf,
    _keep: (TestDisc, TempDir, TempDir, TempDir),
}

/// Starts the hostile disc in one of its modes; `None` where Java or the test application is missing.
pub(super) fn hostile(mode: &str, limits: Limits) -> Option<Hostile> {
    let j = java_for_test()?;
    let td = disc_with("attack.jar", bdjo("a.AttackXlet", &[mode]))?;
    let obj = td.disc.bdj_object("00000").unwrap();
    let persist = TempDir::new();
    let (o, seen, cache, work) = recording(j, persist.path().to_path_buf(), Some(limits));
    let store = o.work_dir.join("own/store");
    let host = Host::start(&td.disc, o).unwrap();
    host.start_title(0xffff, &obj);
    Some(Hostile { host, seen, store, _keep: (td, cache, work, persist) })
}

/// Leaves a process to Java's own limits.
fn no_limits() -> Limits {
    Limits::none()
}

fn wait_end(h: &Host, within: Duration) {
    assert!(h.wait_done(within), "the process was still running after {within:?}");
}

/// Whatever a disc's code does to itself, the process ends when it passes a limit and the host hears
/// of it.
fn limits_case(mode: &str, limits: Limits, want: &str) {
    let Some(h) = hostile(mode, limits) else { return };
    wait_end(&h.host, Duration::from_secs(90));
    let got = h.seen.lock().unwrap().limit.clone();
    assert!(want.is_empty() || got.contains(want), "reason {got:?}, want {want:?}");
}

#[test]
fn hostile_limits_heap() {
    limits_case("heap", no_limits(), "");
}

#[test]
fn hostile_limits_native() {
    limits_case("native", Limits { memory: 500 << 20, every: Duration::from_millis(100), ..Limits::none() }, "memory");
}

#[test]
fn hostile_limits_threads() {
    limits_case("threads", Limits { threads: 300, every: Duration::from_millis(50), ..Limits::none() }, "threads");
}

#[test]
fn hostile_limits_spin() {
    limits_case(
        "spin",
        Limits { cores: 1.0, window: Duration::from_secs(3), every: Duration::from_millis(500), ..Limits::none() },
        "cores",
    );
}

/// What only wastes a disc's own time leaves the process running and answering.
fn flood_case(mode: &str) {
    let Some(h) = hostile(mode, no_limits()) else { return };
    let done = |h: &Hostile, k: &str| h.seen.lock().unwrap().gpr.contains_key(k);
    // what flood-gpr goes on to do to this register does not matter
    assert!(wait_for(Duration::from_secs(20), || done(&h, ATTACK_DONE)), "the application never started");
    // However much it sends, this side stays responsive: reading the link does not take over the
    // machine and every call here returns at once.
    std::thread::sleep(Duration::from_secs(2));
    for _ in 0..20 {
        let start = Instant::now();
        h.host.send("key 10");
        h.host.version();
        h.host.pixel(1, 1);
        h.host.png();
        assert!(start.elapsed() <= Duration::from_secs(2), "a call took {:?}", start.elapsed());
    }
    assert!(!h.host.is_done(), "the process should still be running");
    if mode == "disk" {
        assert!(
            wait_for(Duration::from_secs(30), || h.seen.lock().unwrap().gpr.get("198").is_some_and(|v| v == "1")),
            "the disc's storage never filled up"
        );
        fn size(p: &std::path::Path) -> u64 {
            let Ok(rd) = std::fs::read_dir(p) else { return 0 };
            rd.filter_map(|e| e.ok())
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => size(&e.path()),
                    Ok(m) => m.len(),
                    _ => 0,
                })
                .sum()
        }
        let total = size(&h.store);
        assert!(total <= 65 << 20, "the disc stored {total} bytes");
    }
    // Ending the session ends it, whatever state it left itself in.
    let start = Instant::now();
    h.host.close();
    wait_end(&h.host, Duration::from_secs(10));
    assert!(start.elapsed() <= Duration::from_secs(5), "closing took {:?}", start.elapsed());
}

macro_rules! floods {
    ($($name:ident: $mode:expr),* $(,)?) => {
        $(#[test] fn $name() { flood_case($mode); })*
    };
}

floods! {
    hostile_floods_flood_play: "flood-play",
    hostile_floods_flood_title: "flood-title",
    hostile_floods_flood_gpr: "flood-gpr",
    hostile_floods_flood_log: "flood-log",
    hostile_floods_flood_sound: "flood-sound",
    hostile_floods_direct: "direct",
    hostile_floods_stack: "stack",
    hostile_floods_hang_paint: "hang-paint",
    hostile_floods_kill_threads: "kill-threads",
    hostile_floods_disk: "disk",
}

/// An application that never returns from starting holds nothing up.
#[test]
fn hostile_init() {
    let Some(h) = hostile("hang-init", no_limits()) else { return };
    std::thread::sleep(Duration::from_secs(1));
    h.host.send("stopapps");
    h.host.close();
    wait_end(&h.host, Duration::from_secs(10));
}

/// Where Java is started by another program, the starter holds it to the limits: it looks from outside, and the one
/// that hears the disc only sees Java go.
#[cfg(target_os = "macos")]
#[test]
fn a_starters_java_is_held_to_its_limits() {
    let cases = [
        ("native", Limits { memory: 500 << 20, every: Duration::from_millis(100), ..Limits::none() }),
        ("threads", Limits { threads: 300, every: Duration::from_millis(50), ..Limits::none() }),
        ("spin", Limits { cores: 1.0, window: Duration::from_secs(3), every: Duration::from_millis(500), ..Limits::none() }),
    ];
    for (mode, limits) in cases {
        let Some(j) = java_for_test() else { return };
        let Some(td) = disc_with("attack.jar", bdjo("a.AttackXlet", &[mode])) else { return };
        let obj = td.disc.bdj_object("00000").unwrap();
        let persist = TempDir::new();
        let (mut o, _seen, _cache, _work) = recording(j.clone(), persist.path().to_path_buf(), None);
        let _data = super::attack::start_by_another_under(&mut o, j, crate::bdj::Without::Nothing, Some(limits));
        let host = Host::start(&td.disc, o).unwrap();
        host.start_title(0xffff, &obj);
        wait_end(&host, Duration::from_secs(90));
    }
}
