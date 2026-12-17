// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The libbluray second opinion (Go `libbluray/libbluray_test.go`). The tests put a fake library
//! behind the same seam the loader fills: a `Lib` that hands back title records as libbluray's
//! are, so the code that reads the library's answers is the code under test.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::{Error, Result};
use crate::heuristics::RankOptions;
use crate::libbluray::{self, Lib, LibError, MAX_CHAPTERS, NO_LIBRARY_PATH, OVERRIDE, TitleRec};
use crate::mpls::{AngleClip, Mark, PlayItem, Playlist, Stream};
use crate::open::{Disc, FileExtent, Source};
use crate::synth::TempDir;

struct FakeTitle {
    playlist: u32,
    seconds: f64,
    /// Start times.
    chapters: Vec<f64>,
    angles: u8,
}

#[derive(Default)]
struct FakeLib {
    titles: Vec<FakeTitle>,
    /// Index into `titles`; -1 none.
    main: i32,
    fail_at: Mutex<&'static str>,
    calls: Mutex<Vec<String>>,
    opened: Mutex<String>,
    keyfile: AtomicUsize,
    env: Mutex<HashMap<String, String>>,
    /// Records handed out and not yet given back.
    live: AtomicUsize,
    freed: AtomicUsize,
    /// Every title claims a billion chapters.
    absurd: bool,
}

struct FakeRec<'a> {
    lib: &'a FakeLib,
    t: &'a FakeTitle,
}

impl TitleRec for FakeRec<'_> {
    fn playlist(&self) -> u32 {
        self.t.playlist
    }
    fn duration(&self) -> u64 {
        (self.t.seconds * 90000.0) as u64
    }
    fn clip_count(&self) -> u32 {
        1
    }
    fn angle_count(&self) -> u8 {
        self.t.angles
    }
    fn chapter_count(&self) -> u32 {
        if self.lib.absurd { 1 << 30 } else { self.t.chapters.len() as u32 }
    }
    fn mark_count(&self) -> u32 {
        0
    }
    fn chapter_starts(&self, n: usize) -> Vec<u64> {
        assert!(n <= MAX_CHAPTERS as usize && n <= self.t.chapters.len(), "{n} chapters asked of a record with {}", self.t.chapters.len());
        self.t.chapters.iter().map(|s| (s * 90000.0) as u64).collect()
    }
}

impl Drop for FakeRec<'_> {
    fn drop(&mut self) {
        self.lib.live.fetch_sub(1, Ordering::SeqCst);
        self.lib.freed.fetch_add(1, Ordering::SeqCst);
    }
}

impl FakeLib {
    fn note(&self, s: &str) {
        self.calls.lock().unwrap().push(s.to_string());
    }
    fn calls(&self) -> String {
        self.calls.lock().unwrap().join(" ")
    }
    fn fails(&self, at: &str) -> bool {
        *self.fail_at.lock().unwrap() == at
    }
}

impl Lib for FakeLib {
    fn path(&self) -> String {
        "fake".into()
    }
    fn version(&self) -> (i32, i32, i32) {
        (1, 3, 4)
    }
    fn init(&self) -> usize {
        self.note("init");
        if self.fails("init") { 0 } else { 0xbd }
    }
    fn open_disc(&self, _bd: usize, device: &str, keyfile: usize) -> bool {
        self.note("open");
        *self.opened.lock().unwrap() = device.to_string();
        self.keyfile.store(keyfile, Ordering::SeqCst);
        !self.fails("open")
    }
    fn get_titles(&self, _bd: usize, flags: u8, min_length: u32) -> u32 {
        self.note("titles");
        if flags != 0 || min_length != 0 {
            self.note("FILTERED");
        }
        self.titles.len() as u32
    }
    fn main_title(&self, _bd: usize) -> i32 {
        self.note("main");
        self.main
    }
    fn title_info(&self, _bd: usize, index: u32, _angle: u32) -> Option<Box<dyn TitleRec + '_>> {
        if self.fails("info") && index == 1 {
            return None;
        }
        self.live.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(FakeRec { lib: self, t: &self.titles[index as usize] }))
    }
    fn close(&self, _bd: usize) {
        self.note("close");
    }
    fn setenv(&self, name: &str, value: &str) {
        self.env.lock().unwrap().insert(name.into(), value.into());
    }
}

/// A source that is nothing but a path: enough for a disc built in memory to be handed to a
/// library by name.
struct Folder(String);

impl Source for Folder {
    fn read_file(&self, _: &str, _: i64) -> Result<Vec<u8>> {
        Err(Error::other("no files"))
    }
    fn extents(&self, _: &str) -> Result<Vec<FileExtent>> {
        Err(Error::other("no files"))
    }
    fn list(&self, _: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn files(&self) -> Vec<String> {
        Vec::new()
    }
    fn open(&self, _: &str) -> Result<Arc<dyn witty_isofs::Image>> {
        Err(Error::other("no files"))
    }
    fn describe(&self) -> String {
        self.0.clone()
    }
}

fn item(clip: &str, secs: u32, angles: usize) -> PlayItem {
    PlayItem {
        clip: clip.into(),
        in_: 45000,
        out: 45000 + secs * 45000,
        video: Arc::from(vec![Stream { kind: "video", ..Default::default() }]),
        angles: (0..angles).map(|_| AngleClip { clip: clip.into(), ..Default::default() }).collect(),
        ..Default::default()
    }
}

/// A disc of three playlists whose source is a real folder (kept by the returned guard).
fn test_disc() -> (Disc, TempDir) {
    let dir = TempDir::new();
    let mark = |type_, item, time| Mark { type_, item, time, ..Default::default() };
    let pl = |number, items, marks| Arc::new(Playlist { number, items, marks, ..Default::default() });
    let mut playlists = BTreeMap::new();
    playlists.insert(
        1,
        pl(
            1,
            vec![item("00001", 3000, 1), item("00002", 3000, 1)],
            vec![mark(1, 0, 45000), mark(1, 1, 45000 + 600 * 45000), mark(2, 0, 0)],
        ),
    );
    playlists.insert(2, pl(2, vec![item("00003", 60, 2)], vec![]));
    playlists.insert(3, pl(3, vec![item("00004", 10, 1)], vec![]));
    let d = Disc { source: Some(Box::new(Folder(dir.path().to_string_lossy().into_owned()))), playlists, ..Default::default() };
    (d, dir)
}

fn agreeing() -> FakeLib {
    FakeLib {
        main: 0,
        titles: vec![
            FakeTitle { playlist: 1, seconds: 6000.0, chapters: vec![0.0, 3600.0], angles: 1 },
            FakeTitle { playlist: 2, seconds: 60.4, chapters: vec![], angles: 2 },
            FakeTitle { playlist: 3, seconds: 10.0, chapters: vec![], angles: 1 },
        ],
        ..Default::default()
    }
}

static SERIAL: Mutex<()> = Mutex::new(());

/// Puts the fake behind the seam for as long as the guard lives, one test at a time (the seam is
/// global).
struct Use {
    _serial: MutexGuard<'static, ()>,
}

impl Drop for Use {
    fn drop(&mut self) {
        *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn use_lib(f: &Arc<FakeLib>) -> Use {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let l: Arc<dyn Lib> = f.clone();
    *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = Some(l);
    Use { _serial: g }
}

/// Holds the seam without a fake behind it.
fn no_fake() -> Use {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Use { _serial: g }
}

#[test]
fn read_through_the_library_seam() {
    let f = Arc::new(agreeing());
    let _u = use_lib(&f);
    let (d, _dir) = test_disc();
    let c = libbluray::capability();
    assert!(c.available && c.version == "1.3.4" && c.path == "fake", "capability: {c:?}");
    let info = libbluray::read(&d).expect("read");
    assert!(info.version == "1.3.4" && info.main == 1 && info.titles.len() == 3, "{info:?}");
    let tt = &info.titles[0];
    assert!(
        tt.playlist == 1
            && tt.duration == 6000.0
            && tt.chapters == 2
            && tt.chapter_starts.len() == 2
            && tt.chapter_starts[1] == 3600.0
            && tt.angles == 1,
        "title: {tt:?}"
    );
    assert_eq!(f.calls(), "init open titles main close");
    let src = d.source.as_ref().unwrap().describe();
    assert!(*f.opened.lock().unwrap() == src && f.keyfile.load(Ordering::SeqCst) == 0, "a key file must never be passed");
    assert!(
        f.live.load(Ordering::SeqCst) == 0 && f.freed.load(Ordering::SeqCst) == 3,
        "{} title records not freed",
        f.live.load(Ordering::SeqCst)
    );
    for k in ["LIBAACS_PATH", "LIBBDPLUS_PATH"] {
        assert_eq!(f.env.lock().unwrap().get(k).map(String::as_str), Some(NO_LIBRARY_PATH), "{k} in the library's environment");
        assert_eq!(std::env::var(k).as_deref(), Ok(NO_LIBRARY_PATH), "{k} in the program's");
    }
    let got = libbluray::cross_check(&d);
    assert!(got.is_empty(), "an agreeing library gave {got:?}");
    let (r, note) = libbluray::analyze(&d, RankOptions::default());
    let so = r.second_opinion.as_ref();
    assert!(
        note.is_empty() && so.is_some_and(|so| so.agrees_on_main && so.source == "libbluray 1.3.4" && so.disagreements.is_empty()),
        "note {note:?}, second opinion {so:?}"
    );
    let alone = d.analyze(&RankOptions::default());
    assert!(
        r.confidence > alone.confidence && r.main == alone.main,
        "agreement should raise confidence: {} with, {} without",
        r.confidence,
        alone.confidence
    );
    assert!(r.why.join(" ").contains("libbluray 1.3.4 picks the same feature"), "why: {:?}", r.why);
}

#[test]
fn disagreements_are_surfaced() {
    let mut f = FakeLib {
        main: 1,
        titles: vec![
            FakeTitle { playlist: 1, seconds: 5900.0, chapters: vec![0.0, 3000.0, 4000.0], angles: 1 },
            FakeTitle { playlist: 2, seconds: 60.0, chapters: vec![], angles: 1 },
            FakeTitle { playlist: 9, seconds: 5.0, chapters: vec![], angles: 0 },
        ],
        ..Default::default()
    };
    let (d, _dir) = test_disc();
    {
        let f = Arc::new(FakeLib { titles: std::mem::take(&mut f.titles), main: f.main, ..Default::default() });
        let _u = use_lib(&f);
        let all = libbluray::cross_check(&d).iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n");
        for want in [
            "disc main: WittyBluray 00001, libbluray 00002",
            "playlist 00001 duration: WittyBluray 6000.0s, libbluray 5900.0s",
            "playlist 00001 chapters: WittyBluray 2, libbluray 3",
            "playlist 00002 angles: WittyBluray 2, libbluray 1",
            "playlist 00009 present: WittyBluray no, libbluray yes",
            "libbluray lists fewer playlists",
        ] {
            assert!(all.contains(want), "missing {want:?} in:\n{all}");
        }
        let (r, _) = libbluray::analyze(&d, RankOptions::default());
        let alone = d.analyze(&RankOptions::default());
        assert!(
            r.main == 1 && r.confidence < alone.confidence && r.second_opinion.as_ref().is_some_and(|s| !s.agrees_on_main),
            "main {}, confidence {} against {} alone",
            r.main,
            r.confidence,
            alone.confidence
        );
        assert!(r.warnings.join(" ").contains("libbluray 1.3.4 reads this disc differently"), "warnings: {:?}", r.warnings);
    }
    // Chapter times that differ with the same count.
    let g = Arc::new(FakeLib {
        main: 0,
        titles: vec![
            FakeTitle { playlist: 1, seconds: 6000.0, chapters: vec![0.0, 3000.0], angles: 1 },
            FakeTitle { playlist: 2, seconds: 60.0, chapters: vec![], angles: 2 },
            FakeTitle { playlist: 3, seconds: 10.0, chapters: vec![], angles: 1 },
        ],
        ..Default::default()
    });
    let _u = use_lib(&g);
    let got = libbluray::cross_check(&d);
    assert!(!got.is_empty() && got[0].field == "chapterTimes", "chapter times: {got:?}");
}

#[test]
fn encrypted_discs_never_reach_the_library() {
    type Mark = fn(&mut Disc);
    let cases: [(&str, Mark); 3] = [
        ("encrypted streams", |d| d.encrypted = true),
        ("an AACS folder", |d| d.aacs_folder = true),
        ("a BD+ folder", |d| d.bd_plus = true),
    ];
    for (name, mark) in cases {
        let f = Arc::new(agreeing());
        let _u = use_lib(&f);
        let (mut d, _dir) = test_disc();
        mark(&mut d);
        assert!(matches!(libbluray::read(&d), Err(LibError::Encrypted)), "{name}: read gave something else");
        let got = libbluray::cross_check(&d);
        assert!(got.len() == 1 && got[0].field == "refused", "{name}: cross_check gave {got:?}");
        let (r, note) = libbluray::analyze(&d, RankOptions::default());
        assert!(r.second_opinion.is_none() && !note.is_empty(), "{name}: analyze gave a second opinion");
        assert!(f.calls.lock().unwrap().is_empty(), "{name}: the library was called: {}", f.calls());
    }
    // Go also tried a missing (nil) disc; a Rust function takes a `&Disc`, so there is none.
    assert!(matches!(libbluray::allowed(&Disc::default()), Ok(())));
}

#[test]
fn library_failures_are_an_answer() {
    let (d, _dir) = test_disc();
    for at in ["init", "open"] {
        let f = Arc::new(agreeing());
        *f.fail_at.lock().unwrap() = if at == "init" { "init" } else { "open" };
        let _u = use_lib(&f);
        assert!(libbluray::read(&d).is_err(), "{at} failing gave no error");
        let got = libbluray::cross_check(&d);
        assert!(got.len() == 1 && got[0].field == "error", "{at}: {got:?}");
        let (r, note) = libbluray::analyze(&d, RankOptions::default());
        assert!(
            r.main == 1 && !note.is_empty() && r.second_opinion.is_none(),
            "{at}: ranking without the library: main {}, note {note:?}",
            r.main
        );
    }
    // A title the library gives no record for is left out, the rest kept.
    let f = Arc::new(agreeing());
    *f.fail_at.lock().unwrap() = "info";
    let u = use_lib(&f);
    let info = libbluray::read(&d);
    assert!(info.as_ref().is_ok_and(|i| i.titles.len() == 2) && f.live.load(Ordering::SeqCst) == 0, "{info:?}");
    // A disc that is not a path libbluray could open.
    let (mut gone, _d2) = test_disc();
    gone.source = Some(Box::new(Folder("/nonexistent/disc".into())));
    let before = f.calls.lock().unwrap().len();
    assert!(libbluray::read(&gone).is_err() && f.calls.lock().unwrap().len() == before, "a path that is not there");
    drop(u);
    // Absurd counts from the library are not followed.
    let big = Arc::new(FakeLib { absurd: true, ..agreeing() });
    let _u = use_lib(&big);
    let info = libbluray::read(&d);
    assert!(info.as_ref().is_ok_and(|i| i.titles[0].chapter_starts.is_empty()), "a billion chapters: {info:?}");
}

/// Without a library the module says so and everything still works. On a machine that has
/// libbluray installed this is skipped.
#[test]
fn no_library_is_graceful() {
    let _u = no_fake();
    let c = libbluray::capability();
    if c.available {
        eprintln!("skipped: libbluray {} is installed here ({})", c.version, c.path);
        return;
    }
    assert!(!c.reason.is_empty() && !libbluray::available(), "capability: {c:?}");
    let (d, _dir) = test_disc();
    assert!(matches!(libbluray::read(&d), Err(LibError::Unavailable(_))), "read");
    let got = libbluray::cross_check(&d);
    assert!(got.len() == 1 && got[0].field == "unavailable" && !got[0].note.is_empty(), "cross_check: {got:?}");
    let (r, note) = libbluray::analyze(&d, RankOptions::default());
    assert!(r.main == 1 && !note.is_empty(), "analyze: main {}, note {note:?}", r.main);
}

#[test]
fn loading_can_be_turned_off_or_pointed_elsewhere() {
    // `resolve` is what the environment variable's value goes through, once, when the first
    // question is asked; here it is asked directly, as a once-only cell can't be reset.
    for v in ["off", "0", "no", "false"] {
        let (lib, why) = libbluray::resolve(v);
        assert!(lib.is_none() && why.contains("turned off"), "{v}: {why}");
    }
    let (lib, why) = libbluray::resolve("/nonexistent/libbluray.so.2");
    assert!(lib.is_none() && !why.is_empty(), "a file that is not there: {why}");
    // A library that is not libbluray is turned down, not crashed on.
    if cfg!(target_os = "macos") {
        let (lib, why) = libbluray::resolve("/usr/lib/libSystem.B.dylib");
        assert!(lib.is_none() && why.contains("not a usable libbluray"), "another library: {why}");
    }
}
