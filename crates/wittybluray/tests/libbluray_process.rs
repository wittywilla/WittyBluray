// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's `libbluray` process on the SDK's test host (BLU-004, BLU-008, BLU-050, BIM-219): the module's
//! own programs are its processes, as a real host starts them, with the real manifest and routes. The helper is
//! the one that ships, with libbluray built in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
async fn start(settings: Value) -> WittyHost {
    let c = witty_manifest::check(&root(), None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let exe = env!("CARGO_BIN_EXE_wittybluray").to_owned();
    let commands: BTreeMap<String, Vec<String>> =
        [("main", exe.clone()), ("bdj", exe), ("libbluray", helper())].into_iter().map(|(p, c)| (p.to_owned(), vec![c])).collect();
    let (disc, _) = synth::small_disc(5);
    let files: Vec<(String, Vec<u8>)> = disc.structures().into_iter().collect();
    let mut encrypted = files.clone();
    encrypted.push(("AACS/Unit_Key_RO.inf".into(), vec![0; 64]));
    let o = Options::new(&root(), c.manifest.unwrap(), c.routes, commands)
        .item_files("bd-1", "films", "bluray-folder", "A disc", files)
        .item_files("bd-enc", "films", "bluray-folder", "An encrypted disc", encrypted);
    let h = WittyHost::start(o).unwrap();
    let values: BTreeMap<String, Value> = serde_json::from_value(settings).unwrap();
    h.client(None).put_settings(&witty::host::SettingsPut { values }).await.unwrap();
    h
}

/// The helper program, which another package of the workspace builds: made here when a run of this package's
/// tests alone hasn't.
fn helper() -> String {
    static BUILT: OnceLock<String> = OnceLock::new();
    let build = || {
        let main = Path::new(env!("CARGO_BIN_EXE_wittybluray"));
        let mut c = std::process::Command::new(env!("CARGO"));
        c.current_dir(root()).args(["build", "-q", "-p", "wittybluray-libbluray"]);
        if !cfg!(debug_assertions) {
            c.arg("--release");
        }
        assert!(c.status().unwrap().success(), "the helper didn't build");
        main.with_file_name(format!("wittybluray-libbluray{}", std::env::consts::EXE_SUFFIX)).to_string_lossy().into_owned()
    };
    BUILT.get_or_init(build).clone()
}

/// Calls a route as an app would.
async fn call(h: &WittyHost, who: &Person, method: &str, path: &str, body: Option<Value>) -> (u16, Vec<u8>) {
    let mut r = Request::builder().method(method).uri(path);
    if body.is_some() {
        r = r.header("content-type", "application/json");
    }
    let r = r.body(body.as_ref().map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    match h.request(Some(who), r).await {
        Err(p) => (p.status, format!("{} {}", p.code, p.detail).into_bytes()),
        Ok(a) => {
            let status = a.status().as_u16();
            (status, to_bytes(a.into_body(), usize::MAX).await.unwrap().to_vec())
        }
    }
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

/// BLU-050: an encrypted disc is refused by the main process before the `libbluray` process is ever started.
#[tokio::test(flavor = "multi_thread")]
async fn an_encrypted_disc_is_refused_before_the_process_starts() {
    let h = start(json!({"libbluray": true})).await;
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
    let h = start(json!({})).await;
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
    let h = start(json!({"libbluray": true})).await;
    let so = compare(&h, "bd-1").await;
    assert_eq!(so["source"], "libbluray 1.5.0", "{so}");
    assert_eq!(h.processes()["libbluray"].state(), State::Running, "it stays up a while after answering");
    let main_pid = h.processes()["main"].pid();
    assert!(main_pid.is_some());

    h.processes()["libbluray"].crash();
    let a = json_of(&h, &admin(), "GET", "/discs/bd-1/analysis", None).await;
    assert!(a["ranked"] == true && a["main"].as_i64().is_some_and(|m| m >= 0), "{a}");
    let page = json_of(&h, &admin(), "GET", "/discs/bd-1", None).await;
    assert_eq!(page["main"]["ttn"], a["main"], "{page}");
    let so = compare(&h, "bd-1").await;
    assert_eq!(so["source"], "libbluray 1.5.0", "a new process answered: {so}");
    assert_eq!(h.processes()["main"].pid(), main_pid, "the main process is the same one");
    assert_eq!(h.processes()["main"].state(), State::Running);
    nothing_left(&h);
    h.stop().await;
}

/// The status says which libbluray it is, and it reads the copy of the disc's navigation and agrees with
/// WittyBluray on every playlist's length, chapters and angles, within the memory the manifest gives it.
#[tokio::test(flavor = "multi_thread")]
async fn libbluray_reads_the_disc_as_wittybluray_does() {
    let h = start(json!({"libbluray": true})).await;
    let st = json_of(&h, &admin(), "GET", "/libbluray", None).await;
    assert!(st["available"] == true && !st["version"].as_str().unwrap_or_default().is_empty(), "{st}");
    let version = st["version"].as_str().unwrap().to_owned();
    let viewer = people().into_iter().find(|p| !p.admin).expect("a viewer");
    assert_eq!(call(&h, &viewer, "GET", "/libbluray", None).await.0, 403, "viewers aren't told");
    let so = compare(&h, "bd-1").await;
    assert_eq!(so["source"], format!("libbluray {version}"), "{so}");
    assert!(so["main"].as_i64().unwrap_or(-1) >= 0, "libbluray picked a feature: {so}");
    // It may pick the feature or drop playlists by its own rules ("main", "present"). Lengths, chapters,
    // chapter times and angles must agree.
    for x in so["disagreements"].as_array().cloned().unwrap_or_default() {
        assert!(matches!(x["field"].as_str(), Some("main" | "present")), "libbluray {version} disagrees: {x}");
    }
    eprintln!("libbluray {version} through the process: {so}");
    nothing_left(&h);
    if let Some(u) = h.processes()["libbluray"].usage() {
        eprintln!("the libbluray process holds {} KB, at most {} KB", u.memory >> 10, u.peak >> 10);
        assert!(u.peak.max(u.memory) < LIMIT, "over its budget: {} KB", u.peak.max(u.memory) >> 10);
    }
    h.stop().await;
}
