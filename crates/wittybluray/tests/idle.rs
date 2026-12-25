// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Idle is next to nothing: once the main process has answered and nothing is open, nothing in it
//! wakes it. Only the host does, to ask its health every 30 seconds. This counts wakeups, not a share
//! of a core: Linux keeps an exact count of the times a
//! process gave up the processor (`voluntary_ctxt_switches` in `/proc/<pid>/status`), so the test
//! can't be fooled by how coarsely an operating system measures processor time (Windows counts it in
//! ticks of about 15.6 ms, so a short window can't tell nothing from one tick).

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use witty_host::{Options, WittyHost, people};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Each thread's count of the times it gave up the processor: every wakeup ends in one.
fn switches(pid: u32) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap().flatten() {
        let s = std::fs::read_to_string(t.path().join("status")).unwrap_or_default();
        let n = s.lines().filter_map(|l| l.strip_prefix("voluntary_ctxt_switches:")).filter_map(|v| v.trim().parse::<u64>().ok()).sum();
        let name = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
        out.insert(format!("{} {}", t.file_name().to_string_lossy(), name.trim()), n);
    }
    out
}

/// How many times the threads woke between two counts; a thread that started in between counts whole.
fn woke(before: &BTreeMap<String, u64>, after: &BTreeMap<String, u64>) -> u64 {
    after.iter().map(|(t, n)| n.saturating_sub(before.get(t).copied().unwrap_or(0))).sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_process_does_not_wake_with_nothing_to_do() {
    let c = witty_manifest::check(&root(), None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let exe = env!("CARGO_BIN_EXE_wittybluray").to_owned();
    let commands = BTreeMap::from([("main".to_owned(), vec![exe.clone()]), ("bdj".to_owned(), vec![exe])]);
    let h = WittyHost::start(Options::new(&root(), c.manifest.unwrap(), c.routes, commands)).unwrap();
    let admin = people().into_iter().find(|p| p.admin).unwrap();
    // With Java menus off the status starts no Java, so they are on here.
    let values = BTreeMap::from([("bdj".to_owned(), serde_json::json!("auto"))]);
    h.client(None).put_settings(&witty::host::SettingsPut { values }).await.unwrap();
    // One call starts the main process, has it do some work and opens the Java link.
    let r = Request::builder().uri("/bdj/status").body(Body::empty()).unwrap();
    let _ = h.request(Some(&admin), r).await;
    let pid = h.processes()["main"].pid().expect("main runs");
    // Whatever that call left to finish, finishes, and the threads lent for blocking work (kept 10 s) end.
    tokio::time::sleep(Duration::from_secs(15)).await;
    // Watch 45 seconds, four times a second. The host asks the health every 30 seconds: main wakes to
    // answer, and again within a few seconds as that connection closes. Wakeups closer than 3 seconds
    // are one visit, so the host makes at most two; anything of main's own that wakes every 15
    // seconds or more often makes a third.
    let start = switches(pid);
    let t0 = std::time::Instant::now();
    let (mut last, mut visits, mut seen) = (0, vec![], None::<std::time::Instant>);
    while t0.elapsed() < Duration::from_secs(45) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let n = woke(&start, &switches(pid));
        if n != last {
            if seen.is_none_or(|s| s.elapsed() > Duration::from_secs(3)) {
                visits.push(format!("{:.1}s", t0.elapsed().as_secs_f64()));
            }
            seen = Some(std::time::Instant::now());
            last = n;
        }
    }
    assert!(visits.len() <= 2, "the idle main process woke at {visits:?} ({last} times in all)");
    h.stop().await;
}
