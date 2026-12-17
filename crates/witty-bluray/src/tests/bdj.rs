// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Java host (Go `bdj/bdj_test.go`), and what the other BD-J test files share: a disc whose
//! first play is an application, Java found for tests, and ways to wait for what it does.
//!
//! The tests that need Java find it through JAVA_HOME (or WMS_TEST_JAVA) and skip with a message
//! without one, unless WMS_REQUIRE_JAVA is set: then they fail.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bdj::{Event, Host, Java, Limits, Options, jdk_classes, missing_classes};
use crate::open::{Disc, open};
use crate::synth::{Rnd, TempDir, write_disc};

/// A test application's jar, built by `bdj/java/build.sh`.
pub(super) fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bdj/testdata").join(name)
}

/// Builds a BD-J object with one application.
pub(super) fn bdjo(class: &str, params: &[&str]) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::new();
    fn u32_(b: &mut Vec<u8>, v: u32) {
        b.extend(v.to_be_bytes());
    }
    fn u16_(b: &mut Vec<u8>, v: u16) {
        b.extend(v.to_be_bytes());
    }
    fn str_(b: &mut Vec<u8>, s: &str) {
        b.push(s.len() as u8);
        b.extend(s.as_bytes());
        if (s.len() + 1) & 1 != 0 {
            b.push(0);
        }
    }
    b.extend(b"BDJO0200");
    b.extend([0u8; 40]);
    u32_(&mut b, 10);
    b.extend(b"*****");
    b.extend([0u8; 5]);
    u32_(&mut b, 2);
    b.extend([0, 0]);
    u32_(&mut b, 4);
    u32_(&mut b, 0);
    u32_(&mut b, 0);
    b.extend([1, 0]);
    b.extend([1, 0x10]);
    u32_(&mut b, 0x1234_5678);
    u16_(&mut b, 0x4001);
    b.extend([0u8; 10]);
    u16_(&mut b, 0);
    b.extend([200, 0x70]);
    u16_(&mut b, 0);
    str_(&mut b, "");
    u16_(&mut b, 0);
    str_(&mut b, "00000");
    str_(&mut b, "");
    str_(&mut b, class);
    // The parameters: the block's length, then each one's length byte and text; the block is padded to even.
    let mut block = Vec::new();
    for p in params {
        block.push(p.len() as u8);
        block.extend(p.as_bytes());
    }
    b.push(block.len() as u8);
    b.extend(&block);
    if (block.len() + 1) & 1 != 0 {
        b.push(0);
    }
    u32_(&mut b, 0);
    u16_(&mut b, 0);
    b
}

#[test]
fn parse_own_object() {
    let o = crate::parse_bdj_object("00000", &bdjo("t.TestXlet", &["hello world"])).unwrap();
    assert!(
        o.apps.len() == 1
            && o.apps[0].initial_class == "t.TestXlet"
            && o.apps[0].base_dir == "00000"
            && o.apps[0].params == ["hello world"],
        "{:?}",
        o.apps
    );
}

/// A Java that can run the platform here; `None` (with a message) when there is none, unless
/// WMS_REQUIRE_JAVA says these tests must run.
pub(super) fn java_for_test() -> Option<Java> {
    let cache = TempDir::new();
    let found = Java::find(&std::env::var("WMS_TEST_JAVA").unwrap_or_default()).and_then(|mut j| j.probe(cache.path()).map(|_| j));
    match found {
        Ok(j) => Some(j),
        Err(e) => {
            if std::env::var_os("WMS_REQUIRE_JAVA").is_some_and(|v| !v.is_empty()) {
                panic!("these tests must run here: {e}");
            }
            eprintln!("no usable Java on this machine: {e}");
            None
        }
    }
}

#[test]
fn probe() {
    let Some(mut j) = java_for_test() else { return };
    let cache = TempDir::new();
    let v = j.probe(cache.path()).unwrap();
    eprintln!("Java {v}");
    assert!(!v.is_empty());
}

/// A disc and the folder that holds it.
pub(super) struct TestDisc {
    pub disc: Disc,
    _dir: TempDir,
}

/// A folder holding a disc whose first play is the test application.
pub(super) fn test_disc() -> Option<TestDisc> {
    disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"]))
}

/// A disc whose first play is the given BD-J object and JAR (by name in the test data). `None`
/// when the test application has not been built.
pub(super) fn disc_with(jar: &str, object: Vec<u8>) -> Option<TestDisc> {
    let Ok(jar) = std::fs::read(testdata(jar)) else {
        eprintln!("test application not built");
        return None;
    };
    let mut index = vec![0u8; 78];
    index[..8].copy_from_slice(b"INDX0200");
    index[8..12].copy_from_slice(&78u32.to_be_bytes());
    let mut entry = vec![0u8; 12];
    entry[0] = 2 << 6;
    entry[4] = 3 << 6;
    entry[6..11].copy_from_slice(b"00000");
    index.extend([0, 0, 0, 0]);
    index.extend(&entry);
    index.extend(&entry);
    index.extend([0, 0]);
    let mut mpls = vec![0u8; 90];
    mpls[..8].copy_from_slice(b"MPLS0200");
    mpls[8..12].copy_from_slice(&58u32.to_be_bytes());
    mpls[12..16].copy_from_slice(&70u32.to_be_bytes());
    let mut clpi = vec![0u8; 90];
    clpi[..8].copy_from_slice(b"HDMV0200");
    clpi[8..12].copy_from_slice(&60u32.to_be_bytes());
    clpi[12..16].copy_from_slice(&70u32.to_be_bytes());
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    files.insert("BDMV/index.bdmv".into(), index);
    files.insert("BDMV/MovieObject.bdmv".into(), [b"MOBJ0200".as_slice(), &[0u8; 42]].concat());
    files.insert("BDMV/PLAYLIST/00001.mpls".into(), mpls);
    files.insert("BDMV/CLIPINF/00001.clpi".into(), clpi);
    files.insert("BDMV/STREAM/00001.m2ts".into(), vec![0u8; 192]);
    files.insert("BDMV/BDJO/00000.bdjo".into(), object);
    files.insert("BDMV/JAR/00000.jar".into(), jar);
    files.insert("BDMV/AUXDATA/sound.bdmv".into(), b"BCLK".to_vec());
    let dir = write_disc(&files);
    let disc = open(dir.path()).expect("a disc");
    Some(TestDisc { disc, _dir: dir })
}

/// Waits for something, up to `within`; false when it did not happen.
pub(super) fn wait_for(within: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + within;
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the applications reported: registers they set, and what failed.
#[derive(Default)]
pub(super) struct Seen {
    pub gpr: HashMap<String, String>,
    pub played: Vec<String>,
    pub failed: Vec<String>,
    pub limit: String,
    pub logs: Vec<String>,
}

pub(super) type Shared = Arc<Mutex<Seen>>;

/// Options that record into a `Shared`.
pub(super) fn recording(j: Java, persist: PathBuf, limits: Option<Limits>) -> (Options, Shared, TempDir, TempDir) {
    let (cache, work) = (TempDir::new(), TempDir::new());
    let seen: Shared = Shared::default();
    let mut o = Options::new(j, cache.path().to_path_buf(), work.path().join("session"), persist);
    o.limits = limits;
    let s = seen.clone();
    o.on_event = Some(Box::new(move |e: Event| {
        let mut s = s.lock().unwrap();
        match e.kind.as_str() {
            "gpr" if e.args.len() > 1 => {
                s.gpr.insert(e.args[0].clone(), e.args[1].clone());
            }
            "play" => s.played.push(e.args.first().cloned().unwrap_or_default()),
            "appfailed" => s.failed.extend(e.args),
            "limit" => s.limit = e.args.join(" "),
            _ => {}
        }
    }));
    let s = seen.clone();
    o.log = Some(Box::new(move |l| s.lock().unwrap().logs.push(l.to_string())));
    (o, seen, cache, work)
}

/// A disc's application runs end to end: it draws, gets keys, asks for a playlist, stores a file, and
/// every attempt to leave the sandbox fails.
#[test]
fn application() {
    let Some(j) = java_for_test() else { return };
    let Some(td) = test_disc() else { return };
    let d = &td.disc;
    assert!(d.bdj, "the test disc should be BD-J");
    let obj = d.bdj_object("00000").unwrap();
    let persist = TempDir::new();
    let (o, seen, _cache, work) = recording(j, persist.path().to_path_buf(), None);
    let work_dir = o.work_dir.clone();
    let h = Host::start(d, o).unwrap();
    h.start_title(0xffff, &obj);

    let wait = |what: &str, ok: &dyn Fn(&Seen) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            {
                let s = seen.lock().unwrap();
                if ok(&s) {
                    return;
                }
                assert!(s.failed.is_empty(), "the application failed: {:?}", s.failed);
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait("the application to finish starting", &|s| s.gpr.get("110").is_some_and(|v| v == "1"));
    let names = [
        ("100", "context arguments"),
        ("101", "Class.forName of a forbidden class"),
        ("102", "starting a process"),
        ("103", "reading outside the disc"),
        ("104", "reflection"),
        ("105", "the network"),
        ("106", "the disc's own storage"),
        ("107", "writing to the disc"),
        ("108", "resources from the JAR"),
        ("109", "the class loader's resources"),
    ];
    {
        let s = seen.lock().unwrap();
        for (k, name) in names {
            assert_eq!(s.gpr.get(k).map(String::as_str), Some("1"), "{name}: result {:?}", s.gpr.get(k));
        }
    }
    let score = std::fs::read(persist.path().join("score.txt"));
    assert!(score.as_ref().is_ok_and(|b| b.len() == 3), "stored file: {score:?}");
    assert!(!work_dir.join("vfs/BDMV/evil.txt").exists(), "the application wrote to the disc's files");
    // It drew a red box.
    let hr = &h;
    let pix = |want: [u8; 3]| move || matches!(hr.pixel(50, 50), (r, g, b, 255) if [r, g, b] == want);
    assert!(wait_for(Duration::from_secs(20), pix([255, 0, 0])), "the red box");
    let (r, _, _, a) = h.pixel(500, 500);
    assert!(a == 0 && r == 0, "the plane should be clear elsewhere");
    // Keys: Enter reaches the scene's listener; a colour key reaches the event manager.
    h.send("key 10");
    assert!(wait_for(Duration::from_secs(20), pix([0, 255, 0])), "the green box after Enter");
    h.send("key 403");
    assert!(wait_for(Duration::from_secs(20), pix([0, 0, 255])), "the blue box after the red key");
    // It asked for a playlist; the end of playback reaches its listener.
    wait("the play request", &|s| !s.played.is_empty());
    h.send("plinfo 1 60 1,2 0");
    h.send("time 1.5");
    h.send("ended");
    wait("the end of the playlist", &|s| s.gpr.get("111").is_some_and(|v| v == "1"));
    // A frame can be fetched, and waiting for a new one returns.
    let (b, v) = h.png();
    assert!(!b.is_empty() && v != 0, "PNG: {} bytes, version {v}", b.len());
    assert_eq!(&b[..4], b"\x89PNG");
    let before = h.changes();
    // A frame may still be on its way from the application's own painting: wait for it to settle.
    std::thread::sleep(Duration::from_millis(300));
    let before = h.changes().max(before);
    assert_eq!(h.wait_change(before, Duration::from_millis(50)), before, "nothing changed, yet the count moved");
    h.kick();
    assert_ne!(h.wait_change(before, Duration::from_secs(1)), before, "kick did not wake the wait");
    // When the host goes, Java goes.
    h.close();
    assert!(h.wait_done(Duration::from_secs(10)), "the process did not end");
    drop(work);
}

/// A runtime that dies leaves its reason with whoever started it: this "Java" is the test program,
/// which refuses the runtime's options and stops at once.
#[test]
fn crash_is_reported() {
    let Ok(me) = std::env::current_exe() else { return };
    let Some(td) = test_disc() else { return };
    let (cache, work, persist) = (TempDir::new(), TempDir::new(), TempDir::new());
    let (tx, rx) = channel::<(Option<String>, bool)>();
    let said = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut o = Options::new(
        Java { path: me, version: String::new() },
        cache.path().to_path_buf(),
        work.path().join("w"),
        persist.path().to_path_buf(),
    );
    let s = said.clone();
    o.log = Some(Box::new(move |l| s.lock().unwrap().push(l.to_string())));
    let tx = Mutex::new(tx);
    o.on_exit = Some(Box::new(move |e, stopped| {
        let _ = tx.lock().unwrap().send((e, stopped));
    }));
    assert!(Host::start(&td.disc, o).is_err(), "start should say the runtime stopped");
    let (err, stopped) = rx.recv_timeout(Duration::from_secs(30)).expect("on_exit was never called");
    assert!(err.is_some(), "the exit should be reported as a failure");
    assert!(!stopped, "nobody asked it to stop");
    assert!(wait_for(Duration::from_secs(5), || !said.lock().unwrap().is_empty()), "what it printed was lost");
}

/// A disc's JAR is untrusted, and the check reads it without Java.
#[test]
fn fuzz_class_refs() {
    use crate::bdj::check::class_refs;
    let seeds: [&[u8]; 2] =
        [&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 3, 1, 0, 1, b'x', 7, 0, 1], &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0xff, 0xff, 5]];
    assert_eq!(class_refs(seeds[0]).unwrap(), vec!["x".to_string()]);
    let mut r = Rnd::new(77);
    for seed in seeds {
        let _ = class_refs(seed);
        for _ in 0..1000 {
            let mut b = seed.to_vec();
            for _ in 0..1 + r.intn(4) {
                match r.intn(3) {
                    0 if !b.is_empty() => {
                        let i = r.intn(b.len());
                        b[i] = r.intn(256) as u8;
                    }
                    1 => b.push(r.intn(256) as u8),
                    _ if b.len() > 1 => {
                        b.truncate(r.intn(b.len()));
                    }
                    _ => {}
                }
            }
            let _ = class_refs(&b);
        }
    }
}

#[test]
fn missing_classes_of_the_test_jar() {
    let Ok(jar) = std::fs::read(testdata("00000.jar")) else {
        eprintln!("test application not built");
        return;
    };
    let (missing, n) = missing_classes(&jar).unwrap();
    assert!(n != 0 && missing.is_empty(), "{n} classes, missing {missing:?}");
    assert!(missing_classes(b"not a jar").is_err(), "expected an error");
    assert!(!jdk_classes(&jar).unwrap().is_empty());
}
