// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The disc check. The Go package `diagnose` had no tests of its own; these hold what it reported, on synthetic discs.

use std::sync::Arc;
use std::time::Duration;

use crate::MovieObject;
use crate::diagnose::*;
use crate::synth::{self, SynPlaylist, TempDir, hdmv, ig_menu_stream, new_syn, play};
use crate::{IndexObject, ObjectKind};

const SEC: u32 = 45000;

fn fs_of(d: &std::path::Path) -> Arc<dyn witty_disc_fs::DiscFs> {
    Arc::from(witty_disc_fs::open_path(d).expect("a disc folder"))
}

fn run(dir: &TempDir, o: &DiscOptions) -> (Vec<Finding>, CheckOutcome, Collector) {
    let job = Collector::default();
    let out = check(&job, fs_of(dir.path()), o);
    (job.findings(), out, job)
}

fn titled<'a>(f: &'a [Finding], t: &str) -> Option<&'a Finding> {
    f.iter().find(|f| f.title == t)
}

/// A disc whose first play is playlist 1 with a menu over it; button 1 plays playlist 2, which has none.
fn menu_disc(target: u32) -> TempDir {
    let mut s = new_syn(3);
    s.add_clip("00001", 10 * SEC, 60.0);
    s.add_clip("00002", 10 * SEC, 60.0);
    let mut it = s.item("00001");
    it.ig = true;
    s.pl(1, SynPlaylist { items: vec![it], ..Default::default() });
    let items = s.items(&["00002"]);
    s.pl(2, SynPlaylist { items, ..Default::default() });
    s.objs = vec![MovieObject { commands: vec![play(1)], ..Default::default() }];
    s.first = hdmv(0);
    s.top = hdmv(0);
    s.titles = vec![hdmv(0)];
    let dir = s.shrink().write_folder();
    std::fs::write(dir.path().join("BDMV/STREAM/00001.m2ts"), ig_menu_stream(0x1400, target)).expect("a stream");
    dir
}

#[test]
fn a_clean_disc_is_described() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let (f, out, job) = run(&dir, &DiscOptions::default());
    let t = titled(&f, "This is a Blu-ray").expect("the first finding");
    assert!(t.what.starts_with("A folder, ") && t.severity == Severity::Ok, "{t:?}");
    assert_eq!(titled(&f, "The video isn't encrypted").map(|f| f.severity), Some(Severity::Ok));
    let on = titled(&f, "What's on this Blu-ray").expect("the structure");
    assert!(
        on.details[0].contains("playlists") && on.details.iter().any(|d| d.starts_with("Main feature (best guess): playlist 00800")),
        "{on:?}"
    );
    assert!(on.details.iter().any(|d| d.starts_with("Playlist 00800: ")));
    assert!(titled(&f, "Ranked playlists").is_some_and(|r| r.details.iter().any(|d| d.contains("Playlist 00800"))));
    assert!(titled(&f, "This Blu-ray has decoy playlists").is_some_and(|r| r.severity == Severity::Warn && !r.details.is_empty()));
    assert!(f.iter().all(|f| f.severity != Severity::Problem), "{f:?}");
    assert!(!out.scrambled);
    assert_eq!((out.where_fn)("BDMV/STREAM/readme.txt", 0), "");
    assert_eq!((out.where_fn)("BDMV/STREAM/99999.m2ts", 0), "not used by any playlist");
    let main_clip = {
        let d = crate::open(dir.path()).expect("opens");
        d.main_playlist().expect("a main").items[0].clip.clone()
    };
    assert_eq!((out.where_fn)(&format!("BDMV/STREAM/{main_clip}.m2ts"), 0), "the main feature");
    assert!(job.fraction() > 0.0);
}

#[test]
fn a_folder_that_is_not_a_bluray_is_a_problem() {
    let dir = TempDir::new();
    std::fs::create_dir_all(dir.path().join("VIDEO_TS")).unwrap();
    std::fs::write(dir.path().join("VIDEO_TS").join("a.txt"), b"x").unwrap();
    let (f, out, _) = run(&dir, &DiscOptions::default());
    let p = titled(&f, "The Blu-ray can't be opened").expect("a problem");
    assert!(p.severity == Severity::Problem && p.details[0].starts_with("The engine said: "), "{p:?}");
    assert!(!out.scrambled && (out.where_fn)("x.m2ts", 0).is_empty());
}

#[test]
fn encrypted_streams_are_a_problem_and_the_menus_are_not_pressed() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let mut unit = vec![0u8; 6144];
    unit[0] = 0xc0;
    unit[4] = 0x47;
    for e in std::fs::read_dir(dir.path().join("BDMV/STREAM")).unwrap() {
        std::fs::write(e.unwrap().path(), unit.repeat(2)).unwrap();
    }
    let (f, out, _) = run(&dir, &DiscOptions { crawl: true, ..Default::default() });
    let p = titled(&f, "This Blu-ray is encrypted").expect("encrypted");
    assert_eq!((p.severity, p.fix.as_str()), (Severity::Problem, ENCRYPTED_ADVICE));
    assert!(titled(&f, "The menu buttons weren't pressed").is_some());
    assert!(out.scrambled);
}

#[test]
fn missing_stream_files_of_the_feature_are_a_problem() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let main = crate::open(dir.path()).unwrap().main_playlist().unwrap().items[0].clip.clone();
    std::fs::remove_file(dir.path().join(format!("BDMV/STREAM/{main}.m2ts"))).unwrap();
    let (f, _, _) = run(&dir, &DiscOptions::default());
    let m = titled(&f, "Video files of this Blu-ray are missing").expect("missing");
    // The feature is picked among the playlists whose files can be read, so a clip that is gone is not its.
    assert_eq!(m.severity, Severity::Warn);
    assert!(m.details.contains(&main), "{m:?}");
}

#[test]
fn a_disc_with_no_menu_has_none_to_press() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let (f, _, _) = run(&dir, &DiscOptions { crawl: true, ..Default::default() });
    let n = titled(&f, "This disc has no menu to press").expect("no menu");
    assert!(n.what.starts_with("On starting, it plays playlist 00800 ("), "{n:?}");
}

#[test]
fn the_crawl_presses_buttons_and_finds_the_dead_end() {
    let dir = menu_disc(999);
    let (f, _, _) = run(&dir, &DiscOptions { crawl: true, ..Default::default() });
    let w = titled(&f, "1 menu button leads nowhere").unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(w.severity, Severity::Warn);
    assert_eq!(w.details[0], "1 menu screen visited, 1 button pressed");
    assert!(w.details[1].starts_with("Buttons 1: the disc stopped: "), "{w:?}");
    assert!(w.fix.contains("Blu-ray buttons are numbered by the disc."));
    // Without the crawl nothing is pressed.
    let (f, _, _) = run(&dir, &DiscOptions::default());
    assert!(!f.iter().any(|f| f.title.contains("menu button")));
}

#[test]
fn a_button_that_leads_back_to_the_menu_leads_somewhere() {
    let dir = menu_disc(2);
    let (f, _, _) = run(&dir, &DiscOptions { crawl: true, ..Default::default() });
    let ok = titled(&f, "Every menu button leads somewhere").unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!((ok.severity, ok.details.clone()), (Severity::Ok, vec!["1 menu screen visited, 1 button pressed".to_string()]));
}

#[test]
fn a_crawl_with_no_time_says_it_did_not_finish() {
    let dir = menu_disc(2);
    let o = DiscOptions { crawl: true, crawl_budget: Duration::ZERO, ..Default::default() };
    let (f, _, _) = run(&dir, &o);
    assert!(f.iter().all(|f| f.title != "1 menu button leads nowhere"), "{f:?}");
}

#[test]
fn a_stopped_check_stops() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let job = Collector::default();
    job.stop();
    let out = check(&job, fs_of(dir.path()), &DiscOptions { crawl: true, ..Default::default() });
    assert!(!job.findings().iter().any(|f| f.title.contains("menu")), "{:?}", job.findings());
    assert!(!out.scrambled);
}

#[test]
fn java_menus_are_read_not_run() {
    let mut s = new_syn(6);
    s.add_clip("00001", 10 * SEC, 60.0);
    let items = s.items(&["00001"]);
    s.pl(1, SynPlaylist { items, ..Default::default() });
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    s.first = j.clone();
    s.top = j.clone();
    s.titles = vec![j];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), synth::syn_bdjo("00000", &[1]));
    s.extra.insert("BDMV/JAR/00000.jar".into(), synth::syn_jar(&["bd://0.PLAYLIST:00001"], &[1]));
    let dir = s.shrink().write_folder();
    let (f, _, _) = run(&dir, &DiscOptions { crawl: true, ..Default::default() });
    let b = titled(&f, "This Blu-ray uses Java (BD-J) menus").expect("java");
    assert_eq!(b.details, vec!["1 BD-J object, 1 application, 1 JAR file, 1 class".to_string()]);
    assert_eq!(titled(&f, "BD-J is turned off").map(|f| f.severity), Some(Severity::Info));
    assert!(
        titled(&f, "The server's runtime has every platform part this disc's code names").is_some()
            || titled(&f, "This disc's code names platform parts the server's runtime lacks").is_some()
    );
}

#[test]
fn dead_ends_are_listed_once_with_a_count() {
    let mut d = DeadEnds::default();
    d.add("a", "Buttons 1: a".into());
    d.add("a", "Buttons 2: a".into());
    d.add("a", "Buttons 3: a".into());
    d.add("b", "Buttons 4: b".into());
    assert_eq!(d.total, 2);
    assert_eq!(d.report(), vec!["Buttons 1: a (2 other paths lead to the same end)", "Buttons 4: b"]);
    let mut d = DeadEnds::default();
    for i in 0..MAX_DEAD_ENDS + 5 {
        d.add(&i.to_string(), format!("{i}"));
    }
    assert_eq!((d.total, d.lines.len()), (MAX_DEAD_ENDS + 5, MAX_DEAD_ENDS));
}

#[test]
fn words_for_sizes_and_times() {
    assert_eq!(bytes_text(12), "12 bytes");
    assert_eq!(bytes_text(2048), "2 KB");
    assert_eq!(bytes_text(5 << 20), "5 MB");
    assert_eq!(bytes_text(3 << 30), "3.0 GB");
    assert_eq!(hms(3725.2), "1:02:05");
}
