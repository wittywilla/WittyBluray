// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's `libbluray` process on the SDK's test host (BLU-004, BLU-008, BLU-050, BIM-219): this module's
//! own program is every process, as a real host starts them, with the real manifest and routes. The host
//! fakes where libbluray is installed; no real libbluray is loaded here, so a file that is no library
//! stands in for one, and loading it fails, said in words. What a real one says is tested in the engine
//! and the module's unit tests, with a fake library.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use serde_json::{Value, json};
use witty::module::Person;
use witty_bluray::synth;
use witty_host::{Options, WittyHost, people};
use witty_hostkit::process::State;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The memory the manifest gives the process, in bytes (`witty.json`: 64MB).
const LIMIT: u64 = 64 << 20;

/// The host, with the module's program as every process, the setting as given, `bd-1` a disc that plays
/// and `bd-enc` one that is encrypted (an AACS folder and no stream to look at).
async fn start(settings: Value, more: impl FnOnce(Options) -> Options) -> WittyHost {
    let c = witty_manifest::check(&root(), None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let exe = env!("CARGO_BIN_EXE_wittybluray").to_owned();
    let commands: BTreeMap<String, Vec<String>> =
        ["main", "bdj", "libbluray"].into_iter().map(|p| (p.to_owned(), vec![exe.clone()])).collect();
    let (disc, _) = synth::small_disc(5);
    let files: Vec<(String, Vec<u8>)> = disc.structures().into_iter().collect();
    let mut encrypted = files.clone();
    encrypted.push(("AACS/Unit_Key_RO.inf".into(), vec![0; 64]));
    let o = Options::new(&root(), c.manifest.unwrap(), c.routes, commands)
        .item_files("bd-1", "films", "bluray-folder", "A disc", files)
        .item_files("bd-enc", "films", "bluray-folder", "An encrypted disc", encrypted);
    let h = WittyHost::start(more(o)).unwrap();
    let values: BTreeMap<String, Value> = serde_json::from_value(settings).unwrap();
    h.client(None).put_settings(&witty::host::SettingsPut { values }).await.unwrap();
    h
}

/// A file that is no library, standing in for an installed libbluray.
fn not_a_library(dir: &Path) -> String {
    let p = dir.join(if cfg!(windows) { "libbluray-2.dll" } else { "libbluray.so.2" });
    std::fs::write(&p, "not a library").unwrap();
    p.to_string_lossy().into_owned()
}

/// Calls a route as an app would; a process only just started may be unreachable for a moment (WM3005).
async fn call(h: &WittyHost, who: &Person, method: &str, path: &str, body: Option<Value>) -> (u16, Vec<u8>) {
    for tries in 0..6 {
        let mut r = Request::builder().method(method).uri(path);
        if body.is_some() {
            r = r.header("content-type", "application/json");
        }
        let r = r.body(body.as_ref().map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
        match h.request(Some(who), r).await {
            Err(p) if p.code == "WM3005" && tries < 5 => tokio::time::sleep(Duration::from_millis(200 * (tries + 1))).await,
            Err(p) => return (p.status, format!("{} {}", p.code, p.detail).into_bytes()),
            Ok(a) => {
                let status = a.status().as_u16();
                return (status, to_bytes(a.into_body(), usize::MAX).await.unwrap().to_vec());
            }
        }
    }
    unreachable!()
}

async fn json_of(h: &WittyHost, who: &Person, method: &str, path: &str, body: Option<Value>) -> Value {
    let (status, b) = call(h, who, method, path, body).await;
    assert_eq!(status, 200, "{method} {path}: {}", String::from_utf8_lossy(&b));
    serde_json::from_slice(&b).unwrap()
}

fn admin() -> Person {
    people().into_iter().find(|p| p.admin).expect("an administrator")
}

/// An administrator's "Compare with libbluray": what the ranking says of the second opinion.
async fn compare(h: &WittyHost, item: &str) -> Value {
    let a = json_of(h, &admin(), "POST", &format!("/discs/{item}/analysis"), Some(json!({"secondOpinion": true}))).await;
    assert!(a["rank"].is_object(), "the disc is ranked: {a}");
    a["rank"]["secondOpinion"].clone()
}

/// Nothing of a disc is left in the data folder once libbluray answered.
fn nothing_left(h: &WittyHost) {
    let dir = h.data().join("libbluray");
    let left: Vec<_> = std::fs::read_dir(&dir).map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "left in {dir:?}: {left:?}");
}

/// Without the `libraries` permission the host never starts the process: the status and a comparison say the
/// permission is needed, in words, and the disc is ranked all the same.
#[tokio::test(flavor = "multi_thread")]
async fn the_status_says_the_permission_is_needed_when_it_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = not_a_library(tmp.path());
    let h = start(json!({"blurayLibbluray": true}), |mut o| {
        o.refuse = vec!["libraries".into()];
        o.library("libbluray", Some(&lib))
    })
    .await;
    let st = json_of(&h, &admin(), "GET", "/libbluray", None).await;
    assert_eq!(st["available"], false, "{st}");
    assert!(st["reason"].as_str().unwrap_or_default().contains("needs the libbluray permission"), "{st}");
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("needs the libbluray permission"), "{so}");
    assert_eq!(h.processes()["libbluray"].state(), State::Stopped, "never started");
    // Viewers aren't told.
    let viewer = people().into_iter().find(|p| !p.admin).expect("a viewer");
    assert_eq!(call(&h, &viewer, "GET", "/libbluray", None).await.0, 403);
    h.stop().await;
}

/// The permission granted, but no libbluray on the machine: the status says so.
#[tokio::test(flavor = "multi_thread")]
async fn the_status_says_libbluray_is_not_installed() {
    let h = start(json!({"blurayLibbluray": true}), |o| o.library("libbluray", None)).await;
    let st = json_of(&h, &admin(), "GET", "/libbluray", None).await;
    assert!(st["enabled"] == true && st["available"] == false, "{st}");
    assert!(st["reason"].as_str().unwrap_or_default().contains("libbluray not installed"), "{st}");
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("libbluray not installed"), "{so}");
    nothing_left(&h);
    h.stop().await;
}

/// A file the host says is libbluray but that isn't one: loading it fails, and that is an answer. The process
/// stays within the memory the manifest gives it.
#[tokio::test(flavor = "multi_thread")]
async fn a_library_that_cant_be_loaded_is_said() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = not_a_library(tmp.path());
    let h = start(json!({"blurayLibbluray": true}), |o| o.library("libbluray", Some(&lib))).await;
    let st = json_of(&h, &admin(), "GET", "/libbluray", None).await;
    assert_eq!(st["available"], false, "{st}");
    assert!(st["reason"].as_str().unwrap_or_default().contains("couldn't be loaded"), "{st}");
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("couldn't be loaded"), "{so}");
    assert_eq!(so["main"], -1, "{so}");
    nothing_left(&h);
    if let Some(u) = h.processes()["libbluray"].usage() {
        eprintln!("the libbluray process holds {} KB, at most {} KB", u.memory >> 10, u.peak >> 10);
        assert!(u.peak.max(u.memory) < LIMIT, "over its budget: {} KB", u.peak.max(u.memory) >> 10);
    }
    h.stop().await;
}

/// BLU-050: an encrypted disc is refused by the main process before the `libbluray` process is ever started,
/// with the permission granted and libbluray installed.
#[tokio::test(flavor = "multi_thread")]
async fn an_encrypted_disc_is_refused_before_the_process_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = not_a_library(tmp.path());
    let h = start(json!({"blurayLibbluray": true}), |o| o.library("libbluray", Some(&lib))).await;
    let a = json_of(&h, &admin(), "POST", "/discs/bd-enc/analysis", Some(json!({"secondOpinion": true}))).await;
    assert_eq!(a["protected"], true, "{a}");
    let note = a["rank"]["secondOpinion"]["note"].as_str().unwrap_or_default();
    assert!(note.contains("encrypted discs aren't compared"), "{a}");
    assert!(a["secondOpinion"]["reason"].as_str().unwrap_or_default().contains("encrypted discs aren't compared"), "{a}");
    assert_eq!(h.processes()["libbluray"].state(), State::Stopped, "the process was started for an encrypted disc");
    nothing_left(&h);
    h.stop().await;
}

/// The setting off: nothing is asked and the process isn't started; the comparison says the setting is off.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_setting_off_libbluray_is_not_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = not_a_library(tmp.path());
    let h = start(json!({}), |o| o.library("libbluray", Some(&lib))).await;
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("turned off"), "{so}");
    let a = json_of(&h, &admin(), "GET", "/discs/bd-1/analysis", None).await;
    assert!(a["secondOpinion"]["reason"].as_str().unwrap_or_default().contains("turned off"), "{a}");
    assert_eq!(h.processes()["libbluray"].state(), State::Stopped);
    h.stop().await;
}

/// The `libbluray` process dies while it is up: the main process is the same one and goes on, the disc's
/// ranking and answers work, and the next comparison starts the process again.
#[tokio::test(flavor = "multi_thread")]
async fn the_main_process_goes_on_when_the_libbluray_process_crashes() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = not_a_library(tmp.path());
    let h = start(json!({"blurayLibbluray": true}), |o| o.library("libbluray", Some(&lib))).await;
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("couldn't be loaded"), "{so}");
    assert_eq!(h.processes()["libbluray"].state(), State::Running, "it stays up a while after answering");
    let main_pid = h.processes()["main"].pid();
    assert!(main_pid.is_some());

    h.processes()["libbluray"].crash();
    let a = json_of(&h, &admin(), "GET", "/discs/bd-1/analysis", None).await;
    assert!(a["ranked"] == true && a["main"].as_i64().is_some_and(|m| m >= 0), "{a}");
    let page = json_of(&h, &admin(), "GET", "/discs/bd-1", None).await;
    assert_eq!(page["main"]["ttn"], a["main"], "{page}");
    let so = compare(&h, "bd-1").await;
    assert!(so["note"].as_str().unwrap_or_default().contains("couldn't be loaded"), "a new process answered: {so}");
    assert_eq!(h.processes()["main"].pid(), main_pid, "the main process is the same one");
    assert_eq!(h.processes()["main"].state(), State::Running);
    nothing_left(&h);
    h.stop().await;
}

/// Where a real libbluray is installed on the machines this runs on (the build PC's Linux has 1.3.4), for
/// this test only: the module never searches, the host names the library.
fn installed() -> Option<&'static str> {
    ["/usr/lib/x86_64-linux-gnu/libbluray.so.2", "/usr/lib/aarch64-linux-gnu/libbluray.so.2", "/usr/lib64/libbluray.so.2"]
        .into_iter()
        .find(|p| Path::new(p).exists())
}

/// With a real libbluray: the process loads exactly the library the host names, reads the copy of the disc's
/// navigation, and agrees with WittyBluray on every playlist's length, chapters and angles. Skipped where
/// none is installed.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_libbluray_reads_the_disc_as_wittybluray_does() {
    let Some(lib) = installed() else {
        eprintln!("skipped: no libbluray installed on this machine");
        return;
    };
    let h = start(json!({"blurayLibbluray": true}), |o| o.library("libbluray", Some(lib))).await;
    let st = json_of(&h, &admin(), "GET", "/libbluray", None).await;
    assert!(st["available"] == true && !st["version"].as_str().unwrap_or_default().is_empty(), "{st}");
    let version = st["version"].as_str().unwrap().to_owned();
    let so = compare(&h, "bd-1").await;
    assert_eq!(so["source"], format!("libbluray {version}"), "{so}");
    assert!(so["main"].as_i64().unwrap_or(-1) >= 0, "libbluray picked a feature: {so}");
    // A real libbluray takes chapter times through the clips' entry-point maps, which synthetic clips don't
    // carry, so it puts every chapter at 0 ("chapterTimes"); and it may pick the feature or drop playlists by
    // its own rules ("main", "present"). Lengths, chapter counts and angles must agree.
    for x in so["disagreements"].as_array().cloned().unwrap_or_default() {
        assert!(matches!(x["field"].as_str(), Some("main" | "present" | "chapterTimes")), "libbluray {version} disagrees: {x}");
    }
    eprintln!("libbluray {version} through the process: {so}");
    nothing_left(&h);
    if let Some(u) = h.processes()["libbluray"].usage() {
        eprintln!("the libbluray process holds {} KB, at most {} KB", u.memory >> 10, u.peak >> 10);
        assert!(u.peak.max(u.memory) < LIMIT, "over its budget: {} KB", u.peak.max(u.memory) >> 10);
    }
    h.stop().await;
}
