// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Java host, and what the other BD-J test files share: a disc whose
//! first play is an application, Java found for tests, and ways to wait for what it does.
//!
//! The tests that need Java find it through JAVA_HOME (or WMS_TEST_JAVA) and skip with a message
//! without one, unless WMS_REQUIRE_JAVA is set: then they fail.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bdj::{Event, Host, Java, Limits, Options, jdk_classes, missing_classes};
use crate::open::{Disc, open};
use crate::synth::{Rnd, TempDir, write_disc};

/// A test application's jar, built by `bdj/java/build.sh`.
pub(crate) fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bdj/testdata").join(name)
}

/// A file of the test applications' source.
pub(super) fn java_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bdj/java/testxlet").join(name)
}

pub(super) use crate::synth::bdjo;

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

/// A playlist an object names is five digits; spaces around them are allowed, anything else names none.
#[test]
fn object_playlist_names() {
    use crate::bdjo::playlist_number;
    for (s, want) in [("00001", Some(1)), (" 0801", Some(801)), ("99999", Some(99_999))] {
        assert_eq!(playlist_number(s), want, "{s:?}");
    }
    for s in ["", "   ", "-0001", "+0001", "12ab3", "1 2"] {
        assert_eq!(playlist_number(s), None, "{s:?}");
    }
}

/// A Java that can run the platform here; `None` (with a message) when there is none, unless
/// WMS_REQUIRE_JAVA says these tests must run.
pub(super) fn java_for_test() -> Option<Java> {
    let cache = TempDir::new();
    let found = Java::for_test(&crate::synth::test_java()).and_then(|mut j| j.probe(cache.path()).map(|_| j));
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

/// The options start with one that hides any this Java doesn't know. A limit on memory that a newer Java dropped
/// would then be gone without a word, so here they are tried without it.
#[test]
fn this_java_knows_every_limit_it_is_given() {
    let Some(j) = java_for_test() else { return };
    let args = crate::bdj::jvm_args(&j.path, std::path::Path::new("none.jar"));
    let (first, rest) = args.split_first().unwrap();
    assert_eq!(first, "-XX:+IgnoreUnrecognizedVMOptions");
    let out = std::process::Command::new(&j.path).args(rest).args(["-XX:+PrintFlagsFinal", "-version"]).output().unwrap();
    let (said, flags) = (String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    assert!(out.status.success(), "{said}");
    assert!(!said.contains("removed") && !said.contains("Ignoring option"), "{said}");
    for (flag, bytes) in [
        ("MaxHeapSize", 192u64 << 20),
        ("MaxDirectMemorySize", 32 << 20),
        ("MaxMetaspaceSize", 96 << 20),
        ("CompressedClassSpaceSize", 64 << 20),
        ("ReservedCodeCacheSize", 32 << 20),
    ] {
        let line = flags.lines().find(|l| l.split_whitespace().nth(1) == Some(flag)).unwrap_or_else(|| panic!("no {flag}"));
        assert_eq!(line.split_whitespace().nth(3), Some(bytes.to_string().as_str()), "{line}");
    }
    for (flag, is) in [("DisableAttachMechanism", "true"), ("EnableDynamicAgentLoading", "false")] {
        let line = flags.lines().find(|l| l.split_whitespace().nth(1) == Some(flag)).unwrap_or_else(|| panic!("no {flag}"));
        assert_eq!(line.split_whitespace().nth(3), Some(is), "{line}");
    }
}

/// A disc and the folder that holds it.
pub(super) struct TestDisc {
    pub disc: Disc,
    _dir: TempDir,
}

impl TestDisc {
    /// The folder the disc is in.
    pub fn path(&self) -> &std::path::Path {
        self._dir.path()
    }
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
    let files = crate::synth::bdj_disc_files(jar, object);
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
    let score = std::fs::read(work_dir.join("own/store/score.txt"));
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

// ------------------------------------------------------------------ more of the host

#[test]
fn proc_stat_and_status_are_read() {
    use crate::bdj::limits::parse_proc;
    // The name may hold spaces and parentheses; the numbers follow the last parenthesis.
    let stat = "123 (a (b) c) S 1 123 123 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 17 0 100 1000000 5000 18446744073709551615";
    let u = parse_proc(stat, "Name:\tjava\nVmRSS:\t   2048 kB\nThreads:\t17\n").unwrap();
    assert_eq!((u.cpu, u.threads, u.memory), (Duration::from_millis(3000), 17, 2048 * 1024));
    assert!(parse_proc("1 (x) S 1 2", "").is_none());
    assert!(parse_proc("garbage", "").is_none());
}

#[test]
fn ps_answers_are_read() {
    use crate::bdj::limits::{count_lines, parse_ps};
    let u = parse_ps(" 51200 0:12.50\n").unwrap();
    assert_eq!((u.memory, u.cpu), (51200 * 1024, Duration::from_millis(12500)));
    let u = parse_ps("100 1-02:03:04\n").unwrap();
    assert_eq!(u.cpu, Duration::from_secs(86400 + 2 * 3600 + 3 * 60 + 4));
    assert!(parse_ps("").is_none() && parse_ps("1 2 3").is_none() && parse_ps("x 0:01").is_none());
    assert_eq!(count_lines("USER PID\nme 1\n\nme 1\nme 1\n", 1), 3);
    assert_eq!(count_lines("", 1), 0);
}

/// The watch reads a real process on every system: this one, which holds memory and runs threads.
#[test]
fn usage_of_a_running_process_is_read() {
    let spin = std::thread::spawn(|| (0..50_000_000u64).fold(0u64, |a, b| a.wrapping_add(b.wrapping_mul(b))));
    assert!(spin.join().unwrap() > 0);
    let u = crate::bdj::limits::usage(std::process::id()).expect("this process can be read");
    assert!(u.memory > 1 << 20, "memory {}", u.memory);
    assert!(u.cpu > Duration::ZERO, "processor time {:?}", u.cpu);
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    assert!(u.threads >= 1, "threads {}", u.threads);
    assert!(crate::bdj::limits::usage(u32::MAX - 7).is_none(), "a process that isn't there reads as nothing");
}

/// The watch ends a process for memory, for threads and for cores busy over the whole window, and
/// for nothing less.
#[test]
fn limits_are_applied() {
    use crate::bdj::{Limits, ProcUsage};
    let l = Limits { memory: 100 << 20, threads: 10, disk: 0, cores: 1.0, window: Duration::from_secs(10), every: Duration::from_secs(1) };
    let t0 = Instant::now();
    let mut w = crate::bdj::limits::Watch::default();
    let u = |mb: u64, th: usize, cpu: u64| ProcUsage { memory: mb << 20, threads: th, cpu: Duration::from_secs(cpu) };
    assert!(w.check(&l, t0, u(99, 10, 0)).is_none());
    assert!(w.check(&l, t0 + Duration::from_secs(1), u(101, 5, 1)).unwrap().contains("101 MB"));
    assert!(w.check(&l, t0 + Duration::from_secs(2), u(5, 11, 2)).unwrap().contains("11 threads"));
    // Two cores busy, but not for the whole window yet.
    let mut w = crate::bdj::limits::Watch::default();
    for s in 0..10 {
        assert!(w.check(&l, t0 + Duration::from_secs(s), u(5, 5, 2 * s)).is_none(), "{s}");
    }
    let why = w.check(&l, t0 + Duration::from_secs(10), u(5, 5, 20)).unwrap();
    assert!(why.contains("cores") && why.contains("10s"), "{why}");
    // One core busy is a menu waiting for a key.
    let mut w = crate::bdj::limits::Watch::default();
    for s in 0..30 {
        assert!(w.check(&l, t0 + Duration::from_secs(s), u(5, 5, s)).is_none(), "{s}");
    }
    let d = Limits::default();
    assert!(
        d.memory == 768 << 20
            && d.threads == 512
            && d.window == Duration::from_secs(60)
            && d.every == Duration::from_secs(1)
            && d.cores > 0.0
    );
}

#[test]
fn the_process_can_be_looked_at() {
    // This process is one: the numbers are real where the system gives them.
    let u = crate::bdj::limits::usage(std::process::id());
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        let u = u.expect("usage of this process");
        assert!(u.memory > 0, "{u:?}");
    }
}

#[test]
fn words_on_a_line_are_escaped() {
    assert_eq!(crate::bdj::host::query_escape("a b/c.d~é"), "a+b%2Fc.d~%C3%A9");
}

/// A disc finds its own bookmarks again and nothing else it left, another disc finds nothing, and no session's folder
/// outlives it.
#[test]
fn storage_belongs_to_the_disc() {
    let Some(j) = java_for_test() else { return };
    let kept = TempDir::new();
    // The two differ in their program alone.
    let Some(a) = test_disc() else { return };
    let Some(b) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello another world"])) else { return };
    let runs = |d: &TestDisc, end_well: bool| {
        let (o, seen, _cache, _work) = recording(j.clone(), kept.path().to_path_buf(), None);
        let work = o.work_dir.clone();
        let h = Host::start(&d.disc, o).unwrap();
        h.start_title(0xffff, &d.disc.bdj_object("00000").unwrap());
        assert!(wait_for(Duration::from_secs(20), || seen.lock().unwrap().gpr.contains_key("106")), "the disc's program didn't run");
        assert!(work.join("own/store/score.txt").exists(), "the disc's file is in its session's folder");
        if end_well {
            h.close();
        } else {
            h.send_raw_for_test("quit");
        }
        assert!(h.wait_done(Duration::from_secs(10)));
        assert!(wait_for(Duration::from_secs(5), || !work.exists()), "the session's folder stayed");
        let n = seen.lock().unwrap().gpr.get("112").cloned();
        n.unwrap_or_default()
    };
    assert_eq!(runs(&a, true), "1");
    assert_eq!(runs(&a, true), "2", "its bookmark was lost");
    assert_eq!(runs(&b, true), "1", "another disc found it");
    assert_eq!(runs(&a, false), "3");
    assert_eq!(runs(&a, true), "3", "a session that ended by itself is not kept");
    let mut names: Vec<String> = Vec::new();
    for d in std::fs::read_dir(kept.path()).unwrap().flatten() {
        names.push(d.file_name().to_string_lossy().into_owned());
        assert!(!d.path().join("score.txt").exists(), "a file outside the application's folder was kept");
    }
    assert!(names.len() == 2 && names.iter().all(|n| n.len() == 64), "{names:?}");
}

#[test]
fn java_is_found_where_told() {
    use crate::bdj::LocalJava;
    let dir = TempDir::new();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    std::fs::create_dir_all(dir.path().join("bin")).unwrap();
    std::fs::write(dir.path().join("bin").join(exe), b"").unwrap();
    // A folder means its bin; a program means itself.
    let j = Java::for_test(&dir.path().display().to_string()).unwrap();
    assert_eq!(j.path, dir.path().join("bin").join(exe));
    let j = Java::for_test(&dir.path().join("bin").join(exe).display().to_string()).unwrap();
    assert_eq!(j.path, dir.path().join("bin").join(exe));
    let err = Java::for_test(&dir.path().join("nothing").display().to_string()).unwrap_err().to_string();
    assert!(err.contains("no Java found") && err.contains("nothing"), "{err}");
    let found = LocalJava::new(dir.path()).with_java(&dir.path().display().to_string()).find().unwrap();
    assert!(found.cant_run.is_empty() && found.path.ends_with(exe));
    let json =
        serde_json::to_string(&crate::bdj::local::JavaProbe { version: "21".into(), path: "p".into(), cant_run: "no".into() }).unwrap();
    assert_eq!(json, r#"{"version":"21","path":"p","cantRun":"no"}"#);
}

/// Without the Java that comes with the program there is none, whatever this machine has installed.
#[test]
fn only_the_bundled_java_is_used() {
    let err = Java::bundled().unwrap_err().to_string();
    assert!(err.contains("no Java found"), "{err}");
}

/// The package's runtime is found from the module's program, and from nowhere else.
#[test]
fn the_packages_java_is_found_from_the_modules_program() {
    use crate::bdj::packaged_java;
    let dir = TempDir::new();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let program = dir.path().join("bin").join("linux-x64").join("wittybluray");
    assert_eq!(packaged_java(&program), None, "a package without one");
    let java = |platform: &str| dir.path().join("bundled").join(platform).join("java").join("bin").join(exe);
    std::fs::create_dir_all(java("linux-x64").parent().unwrap()).unwrap();
    std::fs::write(java("linux-x64"), b"").unwrap();
    assert_eq!(packaged_java(&program), None, "not one scripts/java-runtime.sh made");
    let home = dir.path().join("bundled").join("linux-x64").join("java");
    std::fs::write(home.join("runtime.txt"), b"linux-x64").unwrap();
    assert_eq!(packaged_java(&program), Some(java("linux-x64")));
    std::fs::create_dir(home.join("lib")).unwrap();
    std::fs::write(home.join("lib/jrt-fs.jar"), b"").unwrap();
    assert_eq!(packaged_java(&program), None, "a whole Java");
    std::fs::remove_file(home.join("lib/jrt-fs.jar")).unwrap();
    assert_eq!(packaged_java(&dir.path().join("bin").join("macos-x64").join("wittybluray")), None, "another platform's");
    assert_eq!(packaged_java(&dir.path().join("target").join("linux-x64").join("wittybluray")), None, "not a package");
    assert_eq!(packaged_java(std::path::Path::new("wittybluray")), None);
}

/// `Java::probe` and the host cope with a "Java" that is no Java: the error says why.
#[test]
fn a_program_that_is_not_java_cannot_run_bd_j() {
    let Ok(me) = std::env::current_exe() else { return };
    let cache = TempDir::new();
    let mut j = Java { path: me, version: String::new() };
    let e = j.probe(cache.path()).unwrap_err().to_string();
    assert!(e.contains("this Java cannot run BD-J"), "{e}");
}
