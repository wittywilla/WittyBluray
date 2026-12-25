// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's two processes on the SDK's test host (BLU-043, BIM-224): this module's own program is
//! both the main process and `bdj`, as a real host starts them, with the real manifest and routes. A
//! disc's Java runs in `bdj`, and when `bdj` dies the main process and its session go on.
//!
//! The tests that run Java skip without one, unless WMS_REQUIRE_JAVA is set: then they fail.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

/// A Java that can run the platform (`synth::test_java`), or `None` (said) when this machine has none.
fn java() -> Option<String> {
    let cache = tempfile::tempdir().unwrap();
    let found = witty_bluray::bdj::Java::for_test(&synth::test_java())
        .and_then(|mut j| j.probe(cache.path()).map(|_| j.path.display().to_string()));
    match found {
        Ok(p) => Some(p),
        Err(e) => {
            assert!(std::env::var_os("WMS_REQUIRE_JAVA").is_none_or(|v| v.is_empty()), "these tests must run here: {e}");
            eprintln!("no usable Java on this machine: {e}");
            None
        }
    }
}

/// Whether the module may have Java started on this computer at all; where not, there is nothing of these to try.
fn may_run() -> bool {
    let on = witty_bluray::bdj::here_in_room().on;
    if !on {
        eprintln!("not run: Java never starts on this computer");
    }
    on
}

/// The host, with the module's program as both its processes and `bd-java-1` a disc whose first play is
/// the test application.
async fn start(settings: Value) -> WittyHost {
    start_with(settings, |o| o).await
}

async fn start_with(settings: Value, more: impl FnOnce(Options) -> Options) -> WittyHost {
    start_program(&root(), env!("CARGO_BIN_EXE_wittybluray").to_owned(), settings, more).await
}

/// The module as a package of its own in `dir`, with this Java in it, where the module looks for its Java and the host
/// for the room's program (`bundled/<platform>/java` beside `bin/<platform>`): no setting names one.
fn packaged(dir: &Path, java: &str) -> String {
    let manifest = witty_manifest::check(&root(), None).manifest.expect("witty.json");
    for f in witty_manifest::packed(&root(), &manifest) {
        let to = dir.join(&f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root().join(&f), to).unwrap();
    }
    let platform = witty_hostkit::process::platform();
    let exe = Path::new(env!("CARGO_BIN_EXE_wittybluray"));
    let bin = dir.join("bin").join(&platform);
    std::fs::create_dir_all(&bin).unwrap();
    let program = bin.join(exe.file_name().unwrap());
    std::fs::copy(exe, &program).unwrap();
    // `java` may be a link into the runtime's own folder.
    let java = std::fs::canonicalize(java).unwrap();
    let home = dir.join("bundled").join(&platform).join("java");
    copy_all(java.parent().and_then(Path::parent).expect("the runtime's folder"), &home);
    // A whole Java is made to look like the package's own (scripts/java-runtime.sh), or it isn't started.
    for f in ["lib/jrt-fs.jar", "lib/security/cacerts", "conf/net.properties"] {
        let _ = std::fs::remove_file(home.join(f));
    }
    std::fs::write(home.join("runtime.txt"), "test").unwrap();
    program.display().to_string()
}

/// Copies a folder, following links.
fn copy_all(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (p, to) = {
            let e = e.unwrap();
            (e.path(), to.join(e.file_name()))
        };
        if p.is_dir() {
            copy_all(&p, &to);
        } else if p.exists() {
            std::fs::copy(&p, &to).unwrap();
        }
    }
}

async fn start_program(dir: &Path, exe: String, settings: Value, more: impl FnOnce(Options) -> Options) -> WittyHost {
    let c = witty_manifest::check(&root(), None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let commands = BTreeMap::from([
        ("main".to_owned(), vec![exe.clone()]),
        ("bdj".to_owned(), vec![exe.clone()]),
        ("libbluray".to_owned(), vec![exe]),
    ]);
    let jar = std::fs::read(root().join("bdj/testdata/00000.jar")).expect("the test application");
    let files: Vec<(String, Vec<u8>)> = synth::bdj_disc_files(jar, synth::bdjo("t.TestXlet", &["hello world"])).into_iter().collect();
    let o =
        Options::new(dir, c.manifest.unwrap(), c.routes, commands).item_files("bd-java-1", "films", "bluray-folder", "A disc", files);
    let h = WittyHost::start(more(o)).unwrap();
    let values: BTreeMap<String, Value> = serde_json::from_value(settings).unwrap();
    h.client(None).put_settings(&witty::host::SettingsPut { values }).await.unwrap();
    h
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

async fn wait_for<F: AsyncFnMut() -> bool>(within: Duration, mut ok: F) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if ok().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

fn admin() -> Person {
    people().into_iter().find(|p| p.admin).expect("an administrator")
}

/// Opens `bd-java-1`; the session's id and what it shows.
async fn open(h: &WittyHost, who: &Person) -> (String, Value) {
    let v = json_of(h, who, "POST", "/discs/bd-java-1/sessions", Some(json!({}))).await;
    (v["sessionId"].as_str().unwrap().to_owned(), v["presentation"].clone())
}

/// Whether the session's Java has drawn a picture, which comes over the link from `bdj`.
async fn drawn(h: &WittyHost, who: &Person, sid: &str) -> bool {
    let (status, b) = call(h, who, "GET", &format!("/sessions/{sid}/bdj/frame"), None).await;
    status == 200 && b.starts_with(b"\x89PNG")
}

/// The status page asks `bdj`, which is started for it: the main process can't run Java itself. What it answers
/// follows from the package: the version of its Java, or why there is none.
#[tokio::test(flavor = "multi_thread")]
async fn the_java_status_is_asked_of_the_bdj_process() {
    if !may_run() {
        return;
    }
    let package = tempfile::tempdir().unwrap();
    let j = java();
    let h = match &j {
        Some(j) => start_program(package.path(), packaged(package.path(), j), json!({"bdj": "auto"}), |o| o).await,
        None => start(json!({"bdj": "auto"})).await,
    };
    assert_eq!(h.processes()["bdj"].state(), State::Stopped);
    let st = json_of(&h, &admin(), "GET", "/bdj/status", None).await;
    assert_eq!(st["enabled"], true, "{st}");
    let error = st["error"].as_str().unwrap_or_default();
    if j.is_some() {
        assert!(error.is_empty() && !st["version"].as_str().unwrap_or_default().is_empty(), "{st}");
    } else {
        assert!(!error.is_empty(), "{st}");
        assert!(!error.contains("couldn't be reached") && !error.contains("hasn't started"), "bdj answered: {st}");
    }
    let bdj: Vec<_> = h.record().since(0).into_iter().filter(|e| e.process == "bdj").map(|e| e.data).collect();
    assert!(
        !bdj.is_empty(),
        "bdj was started to answer: {:?}",
        h.record().since(0).iter().map(|e| (&e.process, &e.data)).collect::<Vec<_>>()
    );
    h.stop().await;
}

/// An administrator who didn't grant `rooms.run` never has `bdj` started: the status and a session say
/// Java menus aren't allowed, in words, and the disc plays without them.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_permission_for_rooms_java_menus_are_said_not_to_be_allowed() {
    if !may_run() {
        return;
    }
    let h = start_with(json!({"bdj": "auto"}), |mut o| {
        o.refuse = vec!["rooms.run".into()];
        o
    })
    .await;
    let st = json_of(&h, &admin(), "GET", "/bdj/status", None).await;
    assert!(st["error"].as_str().unwrap_or_default().contains("aren't allowed"), "{st}");
    let (_sid, shown) = open(&h, &admin()).await;
    assert_ne!(shown["bdj"].as_bool(), Some(true), "{shown}");
    assert_eq!(h.processes()["bdj"].state(), State::Stopped, "never started");
    h.stop().await;
}

/// The host says when people start and stop playing; the module asks once as it starts and then listens.
#[tokio::test(flavor = "multi_thread")]
async fn the_module_follows_whether_anyone_is_playing() {
    let h = start(json!({})).await;
    h.set_playing(1);
    let asked = || h.record().since(0).iter().any(|e| e.data["operation"] == "getActivity");
    let told = || h.record().since(0).iter().any(|e| e.data["type"] == "activity.changed");
    // The main process starts on the first call.
    let _ = json_of(&h, &admin(), "GET", "/bdj/status", None).await;
    assert!(wait_for(Duration::from_secs(10), async || asked()).await, "{:?}", h.record().since(0));
    h.set_playing(0);
    assert!(wait_for(Duration::from_secs(10), async || told()).await, "{:?}", h.record().since(0));
    h.stop().await;
}

/// A disc's Java runs in `bdj` and its picture reaches the viewer through the main process; `bdj`
/// dies, and the main process and its session go on, playing the disc without it; a new session
/// starts `bdj` again.
#[tokio::test(flavor = "multi_thread")]
async fn the_main_process_goes_on_when_bdj_dies() {
    if !may_run() {
        return;
    }
    let Some(j) = java() else { return };
    let package = tempfile::tempdir().unwrap();
    let h = start_program(package.path(), packaged(package.path(), &j), json!({"bdj": "auto"}), |o| o).await;
    let who = admin();
    let (sid, p) = open(&h, &who).await;
    assert!(p["bdj"].is_object(), "Java runs: {p}");
    assert_eq!(h.processes()["bdj"].state(), State::Running);
    let main_pid = h.processes()["main"].pid();
    assert!(wait_for(Duration::from_secs(30), async || drawn(&h, &who, &sid).await).await, "no picture came from bdj");

    h.processes()["bdj"].crash();
    let gone = wait_for(Duration::from_secs(15), async || {
        let p = json_of(&h, &who, "GET", &format!("/sessions/{sid}"), None).await;
        let p = if p["presentation"].is_object() { p["presentation"].clone() } else { p };
        p["bdj"].is_null() && p["reason"].as_str().unwrap_or_default().contains("stopped unexpectedly")
    })
    .await;
    assert!(gone, "the session didn't hear that its Java ended");
    assert_eq!(h.processes()["main"].pid(), main_pid, "the main process is the same one");
    assert_eq!(h.processes()["main"].state(), State::Running);

    // Another session runs Java again, in a new bdj.
    let (sid2, p) = open(&h, &who).await;
    assert!(p["bdj"].is_object(), "Java runs again: {p}");
    assert!(wait_for(Duration::from_secs(30), async || drawn(&h, &who, &sid2).await).await, "no picture from the new bdj");
    for s in [sid, sid2] {
        let (status, _) = call(&h, &who, "DELETE", &format!("/sessions/{s}"), None).await;
        assert!(status < 300, "{status}");
    }
    h.stop().await;
}
