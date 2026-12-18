// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The libbluray second opinion (Go `libbluray/libbluray_test.go`). The tests hand a fake library
//! to the same seam the loader fills: a `Lib` that hands back title records as libbluray's are, so
//! the code that reads the library's answers is the code under test.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::error::{Error, Result};
use crate::heuristics::RankOptions;
use crate::libbluray::{self, Lib, LibError, MAX_CHAPTERS, NO_LIBRARY_PATH, TitleRec};
use crate::mpls::{AngleClip, Mark, PlayItem, Playlist, Stream};
use crate::open::{Disc, FileExtent, Source, open};
use crate::synth::{TempDir, synth_folder};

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

#[test]
fn read_through_the_library_seam() {
    let f = agreeing();
    let (d, _dir) = test_disc();
    let c = libbluray::capability(&f);
    assert!(c.available && c.version == "1.3.4" && c.path == "fake", "capability: {c:?}");
    let info = libbluray::read(&f, &d).expect("read");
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
    let got = libbluray::cross_check(&f, &d);
    assert!(got.is_empty(), "an agreeing library gave {got:?}");
    let (r, note) = libbluray::analyze(&f, &d, RankOptions::default());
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
    let f = FakeLib {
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
        let all = libbluray::cross_check(&f, &d).iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n");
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
        let (r, _) = libbluray::analyze(&f, &d, RankOptions::default());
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
    let g = FakeLib {
        main: 0,
        titles: vec![
            FakeTitle { playlist: 1, seconds: 6000.0, chapters: vec![0.0, 3000.0], angles: 1 },
            FakeTitle { playlist: 2, seconds: 60.0, chapters: vec![], angles: 2 },
            FakeTitle { playlist: 3, seconds: 10.0, chapters: vec![], angles: 1 },
        ],
        ..Default::default()
    };
    let got = libbluray::cross_check(&g, &d);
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
        let f = agreeing();
        let (mut d, _dir) = test_disc();
        mark(&mut d);
        assert!(matches!(libbluray::read(&f, &d), Err(LibError::Encrypted)), "{name}: read gave something else");
        let got = libbluray::cross_check(&f, &d);
        assert!(got.len() == 1 && got[0].field == "refused", "{name}: cross_check gave {got:?}");
        let (r, note) = libbluray::analyze(&f, &d, RankOptions::default());
        assert!(r.second_opinion.is_none() && !note.is_empty(), "{name}: analyze gave a second opinion");
        // Nor are its files copied for the module's libbluray process.
        let out = TempDir::new();
        assert!(matches!(libbluray::export(&d, out.path()), Err(LibError::Encrypted)), "{name}: exported");
        assert!(std::fs::read_dir(out.path()).unwrap().next().is_none(), "{name}: something was written");
        assert!(f.calls.lock().unwrap().is_empty(), "{name}: the library was called: {}", f.calls());
    }
    // Go also tried a missing (nil) disc; a Rust function takes a `&Disc`, so there is none.
    assert!(matches!(libbluray::allowed(&Disc::default()), Ok(())));
    // A folder with an AACS, BD+ or certificate folder beside its BDMV is never opened either.
    for refused in ["AACS", "BDSVM", "CERTIFICATE", "aacs"] {
        let f = agreeing();
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("BDMV/PLAYLIST")).unwrap();
        std::fs::create_dir_all(dir.path().join(refused)).unwrap();
        assert!(matches!(libbluray::read_folder(&f, dir.path()), Err(LibError::Encrypted)), "{refused}: read");
        assert!(f.calls.lock().unwrap().is_empty(), "{refused}: the library was called: {}", f.calls());
    }
}

#[test]
fn library_failures_are_an_answer() {
    let (d, _dir) = test_disc();
    for at in ["init", "open"] {
        let f = agreeing();
        *f.fail_at.lock().unwrap() = if at == "init" { "init" } else { "open" };
        assert!(libbluray::read(&f, &d).is_err(), "{at} failing gave no error");
        let got = libbluray::cross_check(&f, &d);
        assert!(got.len() == 1 && got[0].field == "error", "{at}: {got:?}");
        let (r, note) = libbluray::analyze(&f, &d, RankOptions::default());
        assert!(
            r.main == 1 && !note.is_empty() && r.second_opinion.is_none(),
            "{at}: ranking without the library: main {}, note {note:?}",
            r.main
        );
    }
    // A title the library gives no record for is left out, the rest kept.
    let f = agreeing();
    *f.fail_at.lock().unwrap() = "info";
    let info = libbluray::read(&f, &d);
    assert!(info.as_ref().is_ok_and(|i| i.titles.len() == 2) && f.live.load(Ordering::SeqCst) == 0, "{info:?}");
    // A disc that is not a path libbluray could open.
    let (mut gone, _d2) = test_disc();
    gone.source = Some(Box::new(Folder("/nonexistent/disc".into())));
    let before = f.calls.lock().unwrap().len();
    assert!(libbluray::read(&f, &gone).is_err() && f.calls.lock().unwrap().len() == before, "a path that is not there");
    // A folder with no BDMV in it.
    let empty = TempDir::new();
    assert!(libbluray::read_folder(&f, empty.path()).is_err() && f.calls.lock().unwrap().len() == before, "no BDMV");
    // Absurd counts from the library are not followed.
    let big = FakeLib { absurd: true, ..agreeing() };
    let info = libbluray::read(&big, &d);
    assert!(info.as_ref().is_ok_and(|i| i.titles[0].chapter_starts.is_empty()), "a billion chapters: {info:?}");
}

/// A library is loaded only from the full path given: nothing is searched for, and a file that
/// is not there or is not libbluray is an answer in words, not a crash.
#[test]
fn a_library_that_cant_be_loaded_is_an_answer() {
    for name in ["", "libbluray.so.2", "libbluray-2.dll", "libbluray.2.dylib"] {
        let why = libbluray::load_path(name).err().unwrap_or_default();
        assert!(why.contains("not the full path"), "{name:?} was searched for: {why}");
    }
    let dir = TempDir::new();
    let gone = dir.path().join("libbluray.so.2");
    let why = libbluray::load_path(&gone.to_string_lossy()).err().unwrap_or_default();
    assert!(why.contains("could not be loaded"), "a file that is not there: {why}");
    // A file that is no library at all.
    let text = dir.path().join("libbluray.dll");
    std::fs::write(&text, "not a library").unwrap();
    let why = libbluray::load_path(&text.to_string_lossy()).err().unwrap_or_default();
    assert!(why.contains("could not be loaded"), "a text file: {why}");
    // A library that is not libbluray is turned down, not crashed on.
    if cfg!(target_os = "macos") {
        let why = libbluray::load_path("/usr/lib/libSystem.B.dylib").err().unwrap_or_default();
        assert!(why.contains("not a usable libbluray"), "another library: {why}");
    }
}

/// Every file under a folder, by its path from there with `/`, and its size.
fn files_under(root: &Path) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap()) {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, e.metadata().unwrap().len());
            }
        }
    }
    out
}

/// What the module's main process hands its libbluray process: the disc's navigation files and
/// their backups, laid out as on the disc, and empty stand-ins for the streams. Never a stream's
/// bytes, nor anything of AACS, BD+ or a certificate, wherever the disc puts it.
#[test]
fn export_copies_only_the_navigation_files() {
    let (src, _) = synth_folder(41);
    let root = src.path();
    // Things that must never be copied, beside the disc's own files.
    for (name, body) in [
        ("BDMV/BACKUP/index.bdmv", std::fs::read(root.join("BDMV/index.bdmv")).unwrap()),
        ("BDMV/META/DL/bdmt_eng.xml", b"<disclib/>".to_vec()),
        ("BDMV/AUXDATA/sound.bdmv", vec![1; 16]),
        ("BDMV/JAR/00000.jar", vec![2; 16]),
        ("BDMV/STREAM/00099.m2ts", vec![0x47; 192]),
        ("CERTIFICATE/id.bdmv", vec![3; 16]),
    ] {
        let p = root.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let d = open(root).expect("open");
    let out = TempDir::new();
    let n = libbluray::export(&d, out.path()).expect("export");
    let got = files_under(out.path());
    assert!(n > 2 && got.contains_key("BDMV/index.bdmv") && got.contains_key("BDMV/BACKUP/index.bdmv"), "{got:?}");
    assert!(got.keys().any(|k| k.starts_with("BDMV/PLAYLIST/")) && got.keys().any(|k| k.starts_with("BDMV/CLIPINF/")), "{got:?}");
    assert!(got.contains_key("BDMV/META/DL/bdmt_eng.xml"), "{got:?}");
    for (name, size) in &got {
        let up = name.to_uppercase();
        assert!(up.starts_with("BDMV/"), "{name} is outside BDMV");
        for never in ["AACS", "BDSVM", "CERTIFICATE", "AUXDATA", "JAR"] {
            assert!(!up.split('/').any(|part| part == never), "{name} was copied");
        }
        if up.starts_with("BDMV/STREAM/") {
            assert_eq!(*size, 0, "{name}: a stream's bytes were copied");
        }
    }
    assert!(!got.contains_key("BDMV/STREAM/00099.m2ts"), "a stream no clip names: {got:?}");
    assert_eq!(got.keys().filter(|k| k.starts_with("BDMV/STREAM/")).count(), d.clips.len(), "a stand-in per clip");
    // The libbluray process reads that folder: the library is pointed at it and nothing else.
    let f = agreeing();
    let info = libbluray::read_folder(&f, out.path()).expect("read the folder");
    assert_eq!(info.titles.len(), 3);
    assert_eq!(*f.opened.lock().unwrap(), out.path().to_string_lossy());
    assert_eq!(f.keyfile.load(Ordering::SeqCst), 0, "a key file must never be passed");
}
