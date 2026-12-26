// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The disc session: an encrypted disc's refusal, the pointer on a menu, the disc's locks, the keys of a menu, the pictures drawn from it and the size
//! refusals before anything is drawn.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use witty_disc_session::{Action, MSG_BLURAY_PROTECTED, Prefs, Presentation, Session, Start, is_protected};

use super::transfer::test_menu;
use crate::mobj::MovieObject;
use crate::mpls::{UO_ANGLE, UO_CHAPTER_SEARCH, UO_PG_CHANGE, UO_PRIMARY_AUDIO};
use crate::session::{BluraySession, JavaEvent, JavaHost, open_session, scrambled};
use crate::synth::*;

const UNIT: usize = 32 * 192;

/// Writes a stream of aligned units to a disc folder.
fn a_stream(unit: &[u8], units: usize) -> TempDir {
    let dir = TempDir::new();
    let stream = dir.path().join("BDMV").join("STREAM");
    std::fs::create_dir_all(&stream).unwrap();
    std::fs::write(stream.join("00000.m2ts"), unit.repeat(units)).unwrap();
    dir
}

fn clear_unit() -> Vec<u8> {
    let mut u = vec![0u8; UNIT];
    for i in (0..UNIT).step_by(192) {
        u[i + 4] = 0x47;
    }
    u
}

/// A unit AACS has scrambled keeps its first header, with the copy bits set, and the rest is noise.
fn scrambled_unit() -> Vec<u8> {
    let mut u = vec![0u8; UNIT];
    u[0] = 0xc0;
    u[4] = 0x47;
    u
}

fn fs_of(dir: &std::path::Path) -> Box<dyn witty_disc_fs::DiscFs> {
    witty_disc_fs::open_path(dir).expect("a disc folder")
}

/// The session decides this for itself, before anything else is done with the disc.
#[test]
fn scrambled_streams() {
    let clear = a_stream(&clear_unit(), 64);
    assert!(!scrambled(fs_of(clear.path()).as_ref()), "a clear disc was called encrypted");
    let bad = a_stream(&scrambled_unit(), 64);
    assert!(scrambled(fs_of(bad.path()).as_ref()), "an encrypted disc wasn't found");
    // As a disc's folder is named, whatever the case.
    assert!(scrambled(fs_of(&bad.path().join("BDMV")).as_ref()), "an encrypted disc wasn't found through its BDMV folder");
    // An AACS folder and nothing to read: nothing could be checked, so it counts. (A folder with no
    // file in it is no part of a `DiscFs`, so the folder holds one file.)
    let nothing = TempDir::new();
    std::fs::create_dir_all(nothing.path().join("AACS")).unwrap();
    std::fs::write(nothing.path().join("AACS").join("Unit_Key_RO.inf"), b"x").unwrap();
    assert!(scrambled(fs_of(nothing.path()).as_ref()), "a disc with an AACS folder and no streams wasn't refused");
    assert!(witty_disc_fs::open_path(nothing.path().join("missing")).is_err(), "something that isn't there opened");
}

/// An encrypted disc is refused at open, before the engine reads it, with the protected refusal; there
/// is no session to ask anything of.
#[test]
fn refused_disc_session_closes_cleanly() {
    let dir = a_stream(&scrambled_unit(), 64);
    let prefs = Prefs { angle: 2, ..Prefs::default() }; // a remembered angle, with nothing to navigate
    let Err(err) = open_session(fs_of(dir.path()), false, prefs.clone()) else { panic!("a protected disc opened") };
    assert!(is_protected(err.as_ref()), "{err}");
    assert_eq!(err.to_string(), MSG_BLURAY_PROTECTED);
    // The same through the opener a module and a player take.
    let Err(err) = (crate::session::opener())(fs_of(dir.path()), false, prefs) else { panic!("a protected disc opened") };
    assert!(is_protected(err.as_ref()));
}

// ------------------------------------------------------------------ a small disc

fn obj(cmds: Vec<crate::mobj::Command>) -> MovieObject {
    MovieObject { commands: cmds, ..Default::default() }
}

/// A disc whose first play is title 1, which plays playlist 1 for ten seconds. `uo` locks the play
/// item.
fn film_disc(uo: u64) -> TempDir {
    let mut mpls = build_mpls(1, 0, &one_item(), &[]);
    mpls[90..98].copy_from_slice(&uo.to_be_bytes());
    let mut pls = BTreeMap::new();
    pls.insert("00001".to_string(), mpls);
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![play(1), jump_title(0)]), obj(vec![play(1), jump_title(0)])];
    let td = simple_disc(&objs, &pls, &[hdmv(2)]);
    td.dir
}

fn session_of(dir: &TempDir, prefs: Prefs) -> BluraySession {
    open_session(fs_of(dir.path()), false, prefs).expect("a session")
}

fn act(kind: &str) -> Action {
    Action { kind: kind.into(), ..Action::default() }
}

/// A clip before the menu knows the one after it, which is then the same stream. Asking changes nothing.
#[test]
fn the_clip_after_an_intro_is_known_early() {
    let mut pls = BTreeMap::new();
    for (n, secs) in [(1, 5), (2, 20), (3, 60)] {
        pls.insert(format!("{n:05}"), build_mpls(1, 0, &[clip_item("00001", secs, 0x1100)], &[]));
    }
    // First play: two clips, then the film.
    let objs = vec![obj(vec![play(1), play(2), jump_title(1)]), obj(vec![play(2), jump_title(0)]), obj(vec![play(3), jump_title(0)])];
    let td = simple_disc(&objs, &pls, &[hdmv(2)]);
    let mut s = session_of(&td.dir, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!(p.kind, "menu", "{p:?}");
    let next = s.upcoming().expect("the second clip");
    assert_eq!(s.upcoming(), Some(next.clone()));
    assert_eq!(s.current().serial, p.serial, "asking changes nothing");
    let q = s.do_action(act("ended"));
    assert_eq!((q.kind.as_str(), q.media.as_ref()), ("menu", Some(&next)));
    // After it comes the film, which isn't a menu's clip.
    assert_eq!(s.upcoming(), None);
    assert_eq!(s.do_action(act("ended")).kind, "title");
    assert_eq!(s.upcoming(), None);
}

/// What the disc forbids is refused, with the reason, and the viewer can turn the locks off.
#[test]
fn locked_actions_are_refused_unless_ignored() {
    let dir = film_disc(UO_PRIMARY_AUDIO | UO_PG_CHANGE | UO_ANGLE | UO_CHAPTER_SEARCH);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!(p.kind, "title", "{p:?}");
    let locks = p.title.as_ref().unwrap().locks.clone();
    for l in ["audio", "subtitle", "angle", "chapter"] {
        assert!(locks.iter().any(|x| x == l), "{l} is locked: {locks:?}");
    }
    // Refused: nothing changes, the answer is the presentation showing with the reason.
    let q = s.do_action(Action { kind: "audio".into(), stream: 1, ..Action::default() });
    assert!(q.reason.contains("doesn't allow"), "{:?}", q.reason);
    assert_eq!((q.serial, q.kind.as_str()), (p.serial, "title"));
    assert_eq!(s.current().serial, p.serial);
    assert_eq!(psr(&s, crate::vm::PSR_AUDIO), 1, "the audio register went with the refused action");
    for k in ["subtitle", "angle", "chapter"] {
        assert!(s.do_action(act(k)).reason.contains("doesn't allow"), "{k}");
    }
    // The viewer turned the locks off: the same action goes through (the stream is rebuilt).
    let mut s = session_of(&dir, Prefs { ignore_locks: true, ..Prefs::default() });
    let p = s.start(&Start::Disc);
    assert!(p.title.as_ref().unwrap().locks.iter().any(|x| x == "audio"), "locks are reported either way");
    let q = s.do_action(Action { kind: "audio".into(), stream: 1, ..Action::default() });
    assert!(q.serial > p.serial && !q.reason.contains("doesn't allow"), "{q:?}");
    assert_eq!(psr(&s, crate::vm::PSR_AUDIO), 2);
    // Nothing is locked on a disc that locks nothing.
    let free = film_disc(0);
    let mut s = session_of(&free, Prefs::default());
    s.start(&Start::Disc);
    let q = s.do_action(Action { kind: "audio".into(), stream: 1, ..Action::default() });
    assert!(!q.reason.contains("doesn't allow"));
}

#[test]
fn info_and_item_start() {
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    let info = s.info();
    assert_eq!((info.kind.as_str(), info.has_menus, info.stereo_3d), ("bluray", true, false));
    assert!(info.notes.is_empty(), "{:?}", info.notes);
    let p = s.start(&Start::Item { ttn: 1, item: 0 });
    assert_eq!(p.kind, "title", "{p:?}");
    let m = p.media.as_ref().unwrap();
    assert_eq!((m.container.as_str(), m.kind.as_str(), m.segments.len()), ("mpegts", "clip", 1));
    assert_eq!(m.token, "p00001-g1-a1100");
    assert_eq!((m.video, m.audio), (0x1011, 0x1100));
    assert!(s.start(&Start::Item { ttn: 99, item: 0 }).kind == "stop");
    // From a place inside the title.
    let p = s.start(&Start::From { ttn: 1, chapter: 0, sec: 4.0 });
    assert!(p.title.as_ref().unwrap().start_sec >= 3.9 && p.media.as_ref().unwrap().start_sec >= 3.9, "{p:?}");
    assert!(s.locate(5.0).is_ok());
    assert_eq!(s.sound(0), None);
    assert!(s.subtitles(1, 0, 0.0, 10.0).unwrap().is_empty());
    assert!(s.subtitles(77, 0, 0.0, 10.0).is_err());
    assert!(s.close().is_ok());
}

// ------------------------------------------------------------------ menus

fn lit(s: &BluraySession) -> i64 {
    s.current().menu.map_or(0, |m| m.selected)
}

/// A menu's page shows its buttons; keys move between them; the pictures are PNG, and a menu bigger
/// than a disc has is not drawn.
#[test]
fn menu_view_keys_and_art() {
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let menu = Arc::new(test_menu());
    let mut p = Presentation { serial: 1, ..Presentation::default() };
    s.core().menu_view(&mut p, &menu, false, 0);
    let v = p.menu.clone().unwrap();
    assert_eq!((v.width, v.height, v.aspect.as_str(), v.buttons.len(), v.selected), (64, 48, "4:3", 1, 2));
    let b = &v.buttons[0];
    assert_eq!((b.n, b.x1, b.y1, b.x2, b.y2, b.sound_select, b.sound_press), (2, 10, 20, 18, 24, 2, 0));
    assert_eq!(v.in_effect, vec![0.5]);
    assert!(v.has_overlay && v.has_highlights && !v.popup);
    for (kind, n, f) in [("overlay", 0, 0), ("highlight", 2, 0), ("effect", 0, 0)] {
        let png = s.art(v.art, kind, n, f, None).unwrap_or_else(|| panic!("{kind}"));
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{kind}");
    }
    assert!(
        s.art(v.art, "effect", 1, 0, None).is_none()
            && s.art(v.art, "highlight", 5, 0, None).is_none()
            && s.art(v.art, "highlight", 2, 257, None).is_none()
    );
    assert!(s.art(v.art + 1000, "overlay", 0, 0, None).is_none() && s.art(v.art, "nonsense", 0, 0, None).is_none());
    // A key towards a button that isn't there changes nothing.
    s.current_for_test(p);
    assert_eq!(lit(&s), 2);
    assert_eq!(s.do_action(Action { kind: "key".into(), key: "left".into(), ..Action::default() }).menu.unwrap().selected, 2);
    // Too big to draw: refused before a frame is allocated.
    let mut big = test_menu();
    big.width = 3841;
    big.height = 2160;
    let big = Arc::new(big);
    let mut q = Presentation { serial: 2, ..Presentation::default() };
    s.core().menu_view(&mut q, &big, false, 0);
    let key = q.menu.unwrap().art;
    assert!(s.art(key, "overlay", 0, 0, None).is_none(), "a menu wider than 3840 was drawn");
    let mut uhd = test_menu();
    (uhd.width, uhd.height) = (3840, 2160);
    let mut q = Presentation { serial: 3, ..Presentation::default() };
    s.core().menu_view(&mut q, &Arc::new(uhd), false, 0);
    assert_eq!(&s.art(q.menu.unwrap().art, "overlay", 0, 0, None).unwrap()[..4], b"\x89PNG");
}

/// The width and height a PNG says it is.
fn png_size(png: &[u8]) -> (u32, u32) {
    let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (be(16), be(20))
}

/// A menu asked for at the viewer's size is drawn at that size; nothing (or nothing usable) asked for is the
/// menu's own; a size past the largest frame is drawn at the largest, keeping its shape; and the pictures
/// kept follow the last size asked for.
#[test]
fn menu_art_is_drawn_at_the_size_asked_for() {
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let menu = Arc::new(test_menu());
    let mut p = Presentation { serial: 1, ..Presentation::default() };
    s.core().menu_view(&mut p, &menu, false, 0);
    let art = p.menu.unwrap().art;
    for (kind, n) in [("overlay", 0), ("highlight", 2), ("effect", 0)] {
        assert_eq!(png_size(&s.art(art, kind, n, 0, None).unwrap()), (64, 48), "{kind} at its own size");
        assert_eq!(png_size(&s.art(art, kind, n, 0, Some((640, 480))).unwrap()), (640, 480), "{kind} at the viewer's");
        assert_eq!(png_size(&s.art(art, kind, n, 0, Some((0, 480))).unwrap()), (64, 48), "{kind} at a size of nothing");
    }
    assert_eq!(png_size(&s.art(art, "overlay", 0, 0, Some((7680, 4320))).unwrap()), (3840, 2160), "past the largest frame");
    assert_eq!(png_size(&s.art(art, "overlay", 0, 0, Some((8000, 2000))).unwrap()), (3840, 960), "its shape kept");
    // A viewer whose size changes gets the pictures redrawn, not the ones kept at the old size.
    assert_eq!(png_size(&s.art(art, "highlight", 2, 0, Some((320, 240))).unwrap()), (320, 240));
    assert_eq!(png_size(&s.art(art, "highlight", 2, 0, Some((128, 96))).unwrap()), (128, 96));
    assert_eq!(png_size(&s.art(art, "highlight", 2, 0, None).unwrap()), (64, 48));
}

// ------------------------------------------------------------------ the Java seam

/// Keeps what was sent to the applications.
#[derive(Default)]
struct SentHost {
    sent: Arc<Mutex<Vec<String>>>,
}

impl JavaHost for SentHost {
    fn sync(&self, _r: &crate::vm::Registers) {}
    fn start_title(&self, _title: i64, _o: &crate::BDJObject) {}
    fn send(&self, line: &str) {
        self.sent.lock().unwrap().push(line.to_string());
    }
    fn png(&self) -> (Vec<u8>, i64) {
        (Vec::new(), 0)
    }
    fn version(&self) -> i64 {
        0
    }
    fn close(&self) {}
}

/// A Java disc's opening clip names the key that passes it, and only one the disc's rules allow.
#[test]
fn a_java_clip_says_which_key_passes_it() {
    use crate::mpls::{UO_MENU_CALL, UO_SKIP_TO_NEXT};
    for (forbidden, key) in [(0, "next"), (UO_SKIP_TO_NEXT, "menu"), (UO_SKIP_TO_NEXT | UO_MENU_CALL, "")] {
        for ignore_locks in [false, true] {
            let mut pls = BTreeMap::new();
            let mut mpls = build_mpls(1, 0, &[clip_item("00001", 5, 0x1100)], &[]);
            mpls[90..98].copy_from_slice(&u64::to_be_bytes(forbidden));
            pls.insert("00001".to_string(), mpls);
            let td = simple_disc(&[obj(vec![play(1), jump_title(1)]), obj(vec![play(1)])], &pls, &[hdmv(1)]);
            let mut s = session_of(&td.dir, Prefs { ignore_locks, ..Prefs::default() });
            s.start(&Start::Disc);
            s.attach_java(Arc::new(SentHost::default()));
            s.java_on_screen(true);
            s.java_event(&JavaEvent { kind: "play".into(), args: ["1", "-1", "-1", "0"].map(String::from).to_vec() });
            let p = s.current();
            assert_eq!((p.kind.as_str(), p.bdj.unwrap().skip.as_str()), ("menu", key), "forbidden {forbidden:x}");
        }
    }
}

#[test]
fn taps_reach_only_applications_that_take_a_pointer() {
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let host = SentHost::default();
    let sent = host.sent.clone();
    s.attach_java(Arc::new(host));
    s.java_on_screen(true);
    assert!(s.bdj().is_some());
    let tap = Action { kind: "pointer".into(), x: 960, y: 540, ..Action::default() };
    let p = s.do_action(tap.clone()); // a tap during a Java menu is the applications' to handle
    assert!(p.bdj.is_some());
    assert!(sent.lock().unwrap().is_empty(), "sent {:?} to applications that take no pointer", sent.lock().unwrap());
    s.java_event(&JavaEvent { kind: "pointer".into(), args: vec!["1".into()] });
    assert!(s.current().bdj.unwrap().pointer, "the player hears that the applications take a pointer");
    assert!(s.bdj().unwrap().poll(0, Duration::from_millis(10)).presentation.is_some_and(|p| p.bdj.is_some_and(|v| v.pointer)));
    s.do_action(tap);
    s.do_action(Action { kind: "pointer".into(), x: 1920, y: 10, ..Action::default() });
    s.do_action(Action { kind: "pointer".into(), x: -1, y: 10, ..Action::default() });
    assert_eq!(*sent.lock().unwrap(), vec!["pointer 960 540".to_string()]);
    s.java_event(&JavaEvent { kind: "pointer".into(), args: vec!["0".into()] });
    assert!(!s.current().bdj.unwrap().pointer, "an application that stops listening takes taps no longer");
    // The video's place is checked like any disc data.
    s.java_event(&JavaEvent { kind: "video".into(), args: vec!["0".into(), "0".into(), "1921".into(), "10".into()] });
    assert!(s.current().bdj.unwrap().video.is_empty());
    s.java_event(&JavaEvent { kind: "video".into(), args: vec!["10".into(), "20".into(), "640".into(), "360".into()] });
    assert_eq!(s.current().bdj.unwrap().video, vec![10, 20, 640, 360]);
}

/// With no Java attached, a disc of Java titles plays from its playlists, and the note says so.
#[test]
fn a_java_disc_says_so_and_plays_from_its_playlists() {
    use crate::index::{IndexObject, ObjectKind};
    let mut pls = BTreeMap::new();
    pls.insert("00001".to_string(), build_mpls(1, 0, &one_item(), &[]));
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![play(1), jump_title(0)])];
    let java = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), interactive: true, ..Default::default() };
    let td = simple_disc(&objs, &pls, &[java]);
    let mut s = session_of(&td.dir, Prefs { bdj: true, ..Prefs::default() });
    assert!(s.bdj().is_none());
    let notes = s.info().notes;
    assert!(notes.len() == 1 && notes[0].contains("Java"), "{notes:?}");
    let p = s.start(&Start::Disc);
    assert!(p.kind == "title" && p.reason.contains("Java"), "{p:?}");
    let mut s = session_of(&td.dir, Prefs::default());
    assert!(s.info().notes[0].contains("Java is off"));
    assert_eq!(s.start(&Start::Disc).kind, "title");
}

/// Whether a playlist is HDR, and the picture's height: HEVC with an HDR transfer or BT.2020 colours is HDR; the
/// height comes from the playlist's video format.
#[test]
fn hdr_and_picture_height() {
    use crate::mpls::Stream;
    use crate::session::layout::{frame_size, is_hdr};
    let hevc = |dr, cs| Stream { coding: 0x24, dynamic_range: dr, color_space: cs, ..Stream::default() };
    assert!(is_hdr(&hevc(1, 0)));
    assert!(is_hdr(&hevc(0, 2)));
    assert!(!is_hdr(&hevc(0, 1)));
    assert!(!is_hdr(&Stream { coding: 0x1b, dynamic_range: 1, ..Stream::default() }));
    assert_eq!(frame_size(8).1, 2160);
    assert_eq!(frame_size(6).1, 1080);
    assert_eq!(frame_size(1).1, 480);
}

// ------------------------------------------------------------------ Java through a launcher

use crate::session::{JavaLauncher, JavaSink, open_session_with};

/// A Java that is only a recording: what the session sends it, and the sink the test speaks through.
#[derive(Default)]
struct Fake {
    sent: Mutex<Vec<String>>,
    titles: Mutex<Vec<i64>>,
    closed: std::sync::atomic::AtomicBool,
}

impl JavaHost for Fake {
    fn sync(&self, _r: &crate::vm::Registers) {}
    fn start_title(&self, title: i64, _o: &crate::BDJObject) {
        self.titles.lock().unwrap().push(title);
    }
    fn send(&self, line: &str) {
        self.sent.lock().unwrap().push(line.to_string());
    }
    fn png(&self) -> (Vec<u8>, i64) {
        (b"\x89PNG".to_vec(), 1)
    }
    fn version(&self) -> i64 {
        0
    }
    fn close(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Default)]
struct FakeLauncher {
    host: Arc<Fake>,
    sink: Mutex<Option<Arc<dyn JavaSink>>>,
    fail: Option<String>,
}

impl JavaLauncher for FakeLauncher {
    fn start(&self, _d: &Arc<crate::open::Disc>, session: &str, sink: Arc<dyn JavaSink>) -> Result<Arc<dyn JavaHost>, String> {
        assert!(!session.is_empty());
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        *self.sink.lock().unwrap() = Some(sink);
        Ok(self.host.clone())
    }
}

impl FakeLauncher {
    fn say(&self, kind: &str, args: &[&str]) {
        let sink = self.sink.lock().unwrap().clone().expect("Java was started");
        sink.event(JavaEvent { kind: kind.into(), args: args.iter().map(|a| a.to_string()).collect() });
    }
}

/// A disc whose first play runs a Java title that plays playlist 1.
fn java_disc() -> crate::synth::TempDisc {
    use crate::index::{IndexObject, ObjectKind};
    let mut pls = BTreeMap::new();
    pls.insert("00001".to_string(), build_mpls(1, 0, &one_item(), &[]));
    // The top menu goes to the Java title too.
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![jump_title(1)])];
    let java = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), interactive: true, ..Default::default() };
    let td = simple_disc(&objs, &pls, &[java]);
    let p = td.dir.path().join("BDMV/BDJO/00000.bdjo");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, super::bdj::bdjo("t.TestXlet", &[])).unwrap();
    td
}

fn java_session(td: &crate::synth::TempDisc, l: &Arc<FakeLauncher>) -> BluraySession {
    open_session_with(fs_of(td.dir.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(l.clone())).expect("a session")
}

fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    assert!(super::bdj::wait_for(Duration::from_secs(10), &mut ok), "timed out waiting for {what}");
}

#[test]
fn a_java_title_starts_follows_requests_and_gives_up() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    assert!(s.info().notes.is_empty(), "{:?}", s.info().notes);
    let p = s.start(&Start::Disc);
    assert!(p.kind == "menu" && p.bdj.is_some(), "{p:?}");
    assert_eq!(*l.host.titles.lock().unwrap(), vec![1]);
    let poll = s.bdj().expect("a poll");
    // The applications ask for a playlist: it plays under their graphics, and they hear its length.
    l.say("play", &["1", "-1", "-1", "0"]);
    eventually("the playlist", || s.current().media.is_some_and(|m| m.kind == "clip"));
    assert!(s.current().bdj.is_some());
    assert!(l.host.sent.lock().unwrap().iter().any(|x| x.starts_with("plinfo 1 ")), "{:?}", l.host.sent.lock().unwrap());
    // One that the disc doesn't have is answered, not played.
    l.say("play", &["77"]);
    eventually("the refusal", || l.host.sent.lock().unwrap().iter().any(|x| x == "playfailed no-such-playlist"));
    // Sounds, pause and seek reach the player once, with the change count.
    l.say("sound", &["3"]);
    l.say("pause", &[]);
    l.say("seek", &["12.5"]);
    let mut seen = (Vec::new(), None, None);
    eventually("what they asked of the player", || {
        let r = poll.poll(0, Duration::from_millis(10));
        seen.0.extend(r.sounds);
        seen.1 = seen.1.or(r.pause);
        seen.2 = seen.2.or(r.seek);
        seen.0 == [3] && seen.1 == Some(true) && seen.2 == Some(12.5)
    });
    assert!(poll.poll(0, Duration::from_millis(10)).sounds.is_empty(), "a sound is played once");
    assert_eq!(poll.frame().as_deref(), Some(b"\x89PNG".as_slice()));
    // The viewer's keys go to them.
    s.do_action(Action { kind: "key".into(), key: "up".into(), ..Action::default() });
    assert_eq!(l.host.sent.lock().unwrap().last().map(String::as_str), Some("key 38"));
    // A title whose applications cannot run plays the feature.
    l.say("appfailed", &["0"]);
    eventually("the fallback", || {
        s.current().bdj.is_none() && s.current().reason == "This disc's menu could not run. Playing the main feature."
    });
    assert!(l.host.sent.lock().unwrap().iter().any(|x| x == "stopapps"));
    // The process ends: the player hears it is gone.
    l.say("exit", &[]);
    eventually("gone", || poll.poll(0, Duration::from_millis(10)).gone);
    s.close().unwrap();
}

#[test]
fn a_java_process_that_stops_on_screen_plays_the_feature() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    s.start(&Start::Disc);
    l.say("limit", &["it used 800 MB of memory"]);
    l.say("exit", &[]);
    eventually("the feature", || s.current().bdj.is_none() && s.current().kind == "title");
    assert!(s.current().reason.contains("stopped because it used 800 MB"), "{:?}", s.current().reason);
}

/// BIM-224: Java that nobody watches is ended (within 30 seconds in use; here, a fraction of a second),
/// and the disc plays its feature with the reason. A player that keeps asking keeps it running.
#[test]
fn java_nobody_watches_is_stopped() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    s.start(&Start::Disc);
    let poll = s.bdj().expect("Java runs");
    s.set_bdj_idle(Duration::from_millis(400));
    let closed = || l.host.closed.load(std::sync::atomic::Ordering::SeqCst);
    for _ in 0..12 {
        poll.poll(0, Duration::from_millis(10));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!closed(), "a watched session keeps its Java");
    }
    eventually("Java to be stopped", closed);
    l.say("exit", &[]);
    eventually("the feature", || s.current().bdj.is_none() && s.current().kind == "title");
    assert!(s.current().reason.contains("nobody was watching"), "{:?}", s.current().reason);
}

#[test]
fn a_menu_that_keeps_closing_gives_way_to_the_feature() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    s.start(&Start::Disc);
    for n in 1..=3 {
        // Its one application ends itself: the disc goes back to its menu, which starts it again.
        l.say("appdestroyed", &[]);
        eventually("the menu again", || l.host.titles.lock().unwrap().len() == n + 1 && s.current().bdj.is_some());
    }
    l.say("appdestroyed", &[]);
    eventually("the feature", || s.current().bdj.is_none() && s.current().reason.contains("keeps closing"));
}

#[test]
fn the_menu_key_stays_with_a_title_that_masks_it() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    let p = s.start(&Start::Disc);
    s.core().mask_menu_call_for_test(true);
    let q = s.do_action(Action { kind: "menu".into(), ..Action::default() });
    assert_eq!(q.serial, p.serial, "the menu call went on to the navigator");
    s.core().mask_menu_call_for_test(false);
    let q = s.do_action(Action { kind: "menu".into(), ..Action::default() });
    assert_ne!(q.serial, p.serial, "the navigator takes the menu call when the title lets it");
}

#[test]
fn java_that_cannot_start_is_said_and_the_disc_plays_without_it() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher { fail: Some("no Java found".into()), ..FakeLauncher::default() });
    let mut s = java_session(&td, &l);
    let p = s.start(&Start::Disc);
    assert!(p.kind == "title" && p.reason.contains("Java could not start (no Java found)"), "{p:?}");
    let notes = s.info().notes;
    assert!(notes.len() == 1 && notes[0].contains("no Java found"), "{notes:?}");
    assert!(s.java_log().iter().any(|x| x.contains("no Java found")));
}

#[test]
fn the_menu_of_a_film_opened_on_its_own_starts_the_disc_first() {
    use crate::index::{IndexObject, ObjectKind};
    let td = java_disc();
    let java = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), interactive: true, ..Default::default() };
    let index = crate::synth::build_index("0200", &crate::synth::hdmv(0), &java, std::slice::from_ref(&java));
    std::fs::write(td.dir.path().join("BDMV/index.bdmv"), index).unwrap();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    let p = s.start(&Start::Title { ttn: 0, chapter: 0 });
    assert!(p.kind == "title" && p.bdj.is_none(), "{p:?}");
    let q = s.do_action(Action { kind: "menu".into(), menu: "title".into(), ..Action::default() });
    assert!(q.kind == "menu" && q.bdj.is_some(), "{q:?}");
    // The first play went to title 1; a bare menu call would have started title 0.
    assert_eq!(*l.host.titles.lock().unwrap(), vec![1]);
}

#[test]
fn closing_the_session_ends_java() {
    let td = java_disc();
    let l = Arc::new(FakeLauncher::default());
    let mut s = java_session(&td, &l);
    s.start(&Start::Disc);
    drop(s);
    assert!(l.host.closed.load(std::sync::atomic::Ordering::SeqCst));
}

/// The whole way, with a real Java: a session over a disc of Java titles starts the title's
/// applications through `LocalJava`, a player polls their picture, and the viewer's key reaches them.
#[test]
fn local_java_runs_a_title_through_the_session() {
    use super::bdj::{bdjo, disc_with, java_for_test, wait_for};
    let Some(j) = java_for_test() else { return };
    let Some(td) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"])) else { return };
    let data = TempDir::new();
    let launcher = Arc::new(crate::bdj::LocalJava::new(data.path()).with_java(&j.path.display().to_string()));
    let mut s = open_session_with(fs_of(td.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(launcher)).expect("a session");
    let p = s.start(&Start::Disc);
    assert!(p.kind == "menu" && p.bdj.is_some(), "{p:?}");
    let poll = s.bdj().unwrap();
    let mut change = 0;
    let mut drawn = false;
    assert!(
        wait_for(Duration::from_secs(30), || {
            let r = poll.poll(change, Duration::from_millis(200));
            change = r.change;
            drawn |= r.frame;
            drawn
        }),
        "no picture came"
    );
    let png = poll.frame().expect("a frame");
    assert_eq!(&png[..4], b"\x89PNG");
    let old = s.current().serial;
    s.do_action(Action { kind: "key".into(), key: "enter".into(), ..Action::default() });
    assert!(
        wait_for(Duration::from_secs(20), || poll.poll(change, Duration::from_millis(200)).frame),
        "the key did not reach the applications"
    );
    assert_eq!(s.current().serial, old);
    s.close().unwrap();
    assert!(poll.poll(0, Duration::from_millis(10)).gone, "the applications ended with the session");
}

// ------------------------------------------------------------------ slideshow music

/// A browsable slideshow keeps its music in a sub-path: `Presentation.music` is that stream laid
/// out with its extents on a clock of its own, and it loops exactly when the sub-path repeats.
#[test]
fn music_is_laid_out_and_loops_with_the_sub_path() {
    for repeat in [true, false] {
        let mut syn = new_syn(if repeat { 91 } else { 92 });
        let (pics, music) = syn.slideshow(1, 90.0, repeat);
        let dir = syn.shrink().write_folder();
        let mut s = session_of(&dir, Prefs::default());
        let p = s.start(&Start::Title { ttn: 1, chapter: 0 });
        assert_eq!(p.kind, "title", "repeat {repeat}: {p:?}");
        let main = p.media.as_ref().expect("the pictures' stream");
        assert_eq!(main.token, "p00001-g1", "the music is not part of the main stream");
        assert_eq!(main.audio, 0, "no audio in the main stream");
        let m = p.music.as_ref().unwrap_or_else(|| panic!("repeat {repeat}: no music in {p:?}"));
        assert_eq!(m.r#loop, repeat, "the loop follows the sub-path's repeat flag");
        assert_eq!((m.kind.as_str(), m.container.as_str(), m.audio), ("clip", "mpegts", 0x1100));
        assert_eq!(m.token, "s0-1100");
        assert!((m.duration - 90.0).abs() < 0.01, "{}", m.duration);
        assert!(!m.extents.is_empty() && m.extents.iter().all(|e| e[2] > 0), "laid out with its extents: {:?}", m.extents);
        assert_eq!(m.files.len(), 1, "{:?}", m.files);
        assert!(m.files[0].to_uppercase().ends_with(&format!("{music}.M2TS")), "{:?}", m.files);
        let want: i64 = s.disc().clip(&music).map_or(0, |c| i64::from(c.packets)) * 192;
        assert_eq!(m.extents.iter().map(|e| e[2]).sum::<i64>(), want, "the whole clip, to its last packet");
        assert!(!m.files[0].to_uppercase().contains(&pics.to_uppercase()), "the music comes from its own clip");
        // The same stream through the public sub-path call.
        let pl = s.disc().playlist(1).cloned().unwrap();
        let (media, again) = s.sub_path_media(&pl, &pl.items[0].audio[0]).unwrap();
        assert_eq!((media.extents == m.extents, again), (true, repeat));
    }
}

// ------------------------------------------------------------------ the actions and the remote's keys

fn key(k: &str) -> Action {
    Action { kind: "key".into(), key: k.into(), ..Action::default() }
}

fn clip_item(clip: &str, secs: u32, audio: u16) -> TestItem {
    TestItem { clip: clip.into(), in_: 45000, out: 45000 * (1 + secs), audio: vec![audio, audio + 1], ..Default::default() }
}

fn chapter_mark(secs_in: u32) -> crate::mpls::Mark {
    crate::mpls::Mark { type_: 1, item: 0, time: 45000 * (1 + secs_in), ..Default::default() }
}

/// A disc whose first play is title 1: playlist 1 (one continuous film of ten seconds with chapters
/// at 0, 4 and 8 seconds). The top menu plays playlist 2, so which of the two is on show says whether
/// the menu was called. `resume` lets the title's object say it wants to be returned to; `timer`
/// has it start a one second navigation timer that runs object 3, which plays playlist 2.
fn program_disc(resume: bool, timer: bool) -> TempDir {
    let mut pls = BTreeMap::new();
    pls.insert(
        "00001".to_string(),
        build_mpls(1, 0, &[clip_item("00001", 10, 0x1100)], &[chapter_mark(0), chapter_mark(4), chapter_mark(8)]),
    );
    pls.insert("00002".to_string(), build_mpls(1, 0, &[clip_item("00002", 10, 0x1100)], &[]));
    let mut title = vec![play(1), jump_title(0)];
    if timer {
        title.insert(0, crate::mobj::Command { op: 0x51c0_0002, dst: 3, src: 1 });
    }
    let objs = vec![
        obj(vec![jump_title(1)]),
        obj(vec![play(2), jump_title(0)]),
        MovieObject { resume_intention: resume, commands: title, ..Default::default() },
        obj(vec![play(2)]),
    ];
    simple_disc(&objs, &pls, &[hdmv(2)]).dir
}

fn psr(s: &BluraySession, n: usize) -> u32 {
    s.nav_mut().registers().psr[n]
}

/// The playlist on show, as its stream's token names it (a menu's background has no title view).
fn ttn_of(p: &Presentation) -> i64 {
    p.media.as_ref().and_then(|m| m.token.strip_prefix('p')).and_then(|t| t.get(..5)).and_then(|n| n.parse().ok()).unwrap_or(-1)
}

/// A navigation timer that runs out is run by the next thing the player says, and a tick before that
/// (or on a disc with no timer) changes nothing.
#[test]
fn action_tick_changes_nothing_until_the_timer_runs_out() {
    let dir = program_disc(false, false);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!((p.kind.as_str(), ttn_of(&p)), ("title", 1), "{p:?}");
    assert_eq!(p.timer_sec, 0.0, "a disc with no timer reports none");
    let q = s.do_action(act("tick"));
    assert_eq!((q.serial, ttn_of(&q), q.kind.as_str()), (p.serial, 1, "title"), "a tick changed what is on show");
    assert_eq!(q.media.as_ref().map(|m| m.token.clone()), p.media.as_ref().map(|m| m.token.clone()));

    let dir = program_disc(false, true);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!(ttn_of(&p), 1, "{p:?}");
    assert!(p.timer_sec > 0.0 && p.timer_sec <= 1.0, "the timer is reported: {}", p.timer_sec);
    let q = s.do_action(act("tick"));
    assert_eq!((q.serial, ttn_of(&q)), (p.serial, 1), "a tick before the timer ran out changed the title");
    std::thread::sleep(Duration::from_millis(1200));
    let q = s.do_action(act("tick"));
    assert!(q.serial > p.serial && ttn_of(&q) == 2, "the timer's object did not run: {q:?}");
    assert_eq!(q.timer_sec, 0.0, "a timer that ran is not reported again");
    let r = s.do_action(act("tick"));
    assert_eq!((r.serial, ttn_of(&r)), (q.serial, 2), "the timer ran twice");
}

/// A menu of two buttons over playlist 1: button 1 (shown as 2) goes to title 1, which plays playlist 2, and button 2 (shown
/// as 3) has no commands. Button 1 links down and right to button 2, which links up and left to it.
fn linked_menu_stream(pid: u16, target: u32) -> Vec<u8> {
    let seg = |typ: u8, data: &[u8]| cat(&[&[typ], &be16(data.len()), data]);
    let pds = seg(0x14, &[0, 0, 1, 235, 128, 128, 255]);
    let pic = |id: u16| seg(0x15, &cat(&[&be16(usize::from(id)), &[0, 0xc0], &[0, 0, 12], &be16(2), &be16(2), &[1, 1, 0, 0, 1, 1, 0, 0]]));
    // Links are button ids; 0xffff has none.
    let group = |id: u16, up: u16, down: u16, left: u16, right: u16, cmds: &[crate::mobj::Command]| {
        let mut g = cat(&[&be16(usize::from(id)), &[1]]);
        g.extend(cat(&[&be16(usize::from(id)), &be16(0), &[0], &be16(100 * usize::from(id)), &be16(50)]));
        g.extend(cat(&[&be16(usize::from(up)), &be16(usize::from(down)), &be16(usize::from(left)), &be16(usize::from(right))]));
        g.extend(cat(&[&be16(1), &be16(1), &[0], &[0], &be16(2), &be16(2), &[0], &[0], &be16(0xffff), &be16(0xffff), &be16(cmds.len())]));
        for c in cmds {
            g.extend(cat(&[&be32(c.op), &be32(c.dst), &be32(c.src)]));
        }
        g
    };
    let mut page = vec![0u8, 0];
    page.extend([0u8; 8]);
    page.extend([0, 0, 0, 0]);
    page.push(0);
    page.extend(cat(&[&be16(1), &be16(0xffff), &[0], &[2]]));
    page.extend(group(1, 0xffff, 2, 0xffff, 2, &[jump_title(target)]));
    page.extend(group(2, 1, 0xffff, 1, 0xffff, &[]));
    let mut ic = vec![0, 0, 0, 0x00];
    ic.extend([0u8; 10]);
    ic.extend([0, 0, 0]);
    ic.push(1);
    ic.extend(page);
    let mut ics = cat(&[&be16(1920), &be16(1080), &[0x10, 0, 0, 0x80, 0xc0]]);
    ics.extend(ic);
    let segs = cat(&[&pds, &pic(1), &pic(2), &seg(0x18, &ics), &seg(0x80, &[])]);
    let mut pes = vec![0, 0, 1, 0xbd];
    pes.extend(be16(segs.len() + 3));
    pes.extend([0x80, 0, 0]);
    pes.extend(segs);
    while !pes.len().is_multiple_of(184) {
        pes.push(0);
    }
    let mut out = Vec::new();
    for (i, c) in pes.chunks(184).enumerate() {
        out.extend(ts_packet(pid, i == 0, c));
    }
    out
}

/// A disc whose first play is playlist 1 with the linked menu over it; the button goes to playlist 2.
fn linked_menu_disc() -> TempDir {
    let mut s = new_syn(3);
    s.add_clip("00001", 450000, 60.0);
    s.add_clip("00002", 450000, 60.0);
    let mut it = s.item("00001");
    it.ig = true;
    s.pl(1, SynPlaylist { items: vec![it], ..Default::default() });
    let items = s.items(&["00002"]);
    s.pl(2, SynPlaylist { items, ..Default::default() });
    s.objs = vec![obj(vec![play(1)]), obj(vec![play(2)])];
    s.first = hdmv(0);
    s.top = hdmv(0);
    s.titles = vec![hdmv(1)];
    let dir = s.shrink().write_folder();
    std::fs::write(dir.path().join("BDMV/STREAM/00001.m2ts"), linked_menu_stream(0x1400, 1)).expect("a stream");
    dir
}

fn menu_session() -> (TempDir, BluraySession, Presentation) {
    let dir = linked_menu_disc();
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!(p.kind, "menu", "{p:?}");
    assert_eq!(p.menu.as_ref().map(|m| (m.buttons.len(), m.selected)), Some((2, 2)), "button 1 is shown selected as 2: {p:?}");
    (dir, s, p)
}

/// The menu's buttons are numbered from 2 on the way out: a button with the id n is shown as n + 1.
#[test]
fn action_press_runs_the_buttons_commands() {
    let (_dir, mut s, p) = menu_session();
    let q = s.do_action(Action { kind: "press".into(), button: 2, ..Action::default() });
    assert!(q.serial > p.serial && q.kind == "title" && ttn_of(&q) == 2, "button 2 plays playlist 2: {q:?}");
    // The second button has no commands: pressing it only selects it, and the menu stays.
    let (_dir, mut s, p) = menu_session();
    let q = s.do_action(Action { kind: "press".into(), button: 3, ..Action::default() });
    assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 3), "{q:?}");
    // A button that is not there changes nothing.
    for n in [0, 1, 4, 99, -1] {
        let q = s.do_action(Action { kind: "press".into(), button: n, ..Action::default() });
        assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 3), "button {n}");
    }
    // Nothing to press while a film plays.
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    let q = s.do_action(Action { kind: "press".into(), button: 2, ..Action::default() });
    assert_eq!((q.serial, q.kind.as_str()), (p.serial, "title"));
}

/// Selecting a button moves the highlight and runs nothing.
#[test]
fn action_select_moves_the_highlight_and_runs_nothing() {
    let (_dir, mut s, p) = menu_session();
    let q = s.do_action(Action { kind: "select".into(), button: 3, ..Action::default() });
    assert_eq!((q.serial, q.kind.as_str(), q.menu.as_ref().map(|m| m.selected)), (p.serial, "menu", Some(3)), "{q:?}");
    assert_eq!(lit(&s), 3);
    // Back to button 1 (which would leave the menu if it were pressed): it is only lit.
    let q = s.do_action(Action { kind: "select".into(), button: 2, ..Action::default() });
    assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 2), "{q:?}");
    // The disc's registers hear which button is lit.
    let q = s.do_action(Action { kind: "select".into(), button: 3, ..Action::default() });
    assert_eq!(q.menu.map(|m| m.selected), Some(3));
    assert_eq!(psr(&s, crate::vm::PSR_BUTTON) >> 10, 0, "the page's registers are not the button's");
    // With no menu showing there is nothing to select.
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    let q = s.do_action(Action { kind: "select".into(), button: 3, ..Action::default() });
    assert_eq!((q.serial, q.kind.as_str(), q.menu.is_none()), (p.serial, "title", true));
}

/// The arrows follow the links the buttons name, and stop where a button links to nothing.
#[test]
fn keys_up_down_left_right_follow_the_links() {
    let (_dir, mut s, p) = menu_session();
    // Button 1 has nothing above or to the left.
    for k in ["up", "left"] {
        let q = s.do_action(key(k));
        assert_eq!((q.serial, lit(&s)), (p.serial, 2), "{k} from the first button");
    }
    let q = s.do_action(key("down"));
    assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 3), "down: {q:?}");
    // Button 2 has nothing below or to the right.
    for k in ["down", "right"] {
        let q = s.do_action(key(k));
        assert_eq!((q.serial, lit(&s)), (p.serial, 3), "{k} from the last button");
    }
    let q = s.do_action(key("up"));
    assert_eq!(lit(&s), 2, "up: {q:?}");
    let q = s.do_action(key("right"));
    assert_eq!((q.serial, lit(&s)), (p.serial, 3), "right: {q:?}");
    let q = s.do_action(key("left"));
    assert_eq!((q.serial, lit(&s)), (p.serial, 2), "left: {q:?}");
    // A key the remote doesn't have does nothing.
    let q = s.do_action(key("nonsense"));
    assert_eq!((q.serial, lit(&s)), (p.serial, 2));
    // Moving does not run a button's commands, and the arrows do nothing while a film plays.
    assert_eq!(s.current().kind, "menu");
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    for k in ["up", "down", "left", "right"] {
        assert_eq!(s.do_action(key(k)).serial, p.serial, "{k} on a film");
    }
}

/// Enter, OK and Select all press the lit button.
#[test]
fn keys_enter_ok_and_select_press_the_lit_button() {
    for k in ["enter", "ok", "select"] {
        let (_dir, mut s, p) = menu_session();
        let q = s.do_action(key(k));
        assert!(q.serial > p.serial && q.kind == "title" && ttn_of(&q) == 2, "{k}: {q:?}");
        // On the button with no commands they press it, and the menu stays.
        let (_dir, mut s, p) = menu_session();
        s.do_action(key("down"));
        let q = s.do_action(key(k));
        assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 3), "{k} on the second button: {q:?}");
    }
}

/// Menu, Root and Title all call the disc's top menu, and the disc may forbid it.
#[test]
fn keys_menu_root_and_title_call_the_menu() {
    for k in ["menu", "root", "title"] {
        let dir = program_disc(false, false);
        let mut s = session_of(&dir, Prefs::default());
        let p = s.start(&Start::Disc);
        assert_eq!(ttn_of(&p), 1);
        let q = s.do_action(key(k));
        assert!(q.serial > p.serial && ttn_of(&q) == 2, "{k} did not call the top menu: {q:?}");
    }
    // A disc that forbids the menu here keeps the viewer where they are.
    let dir = film_disc(crate::mpls::UO_MENU_CALL);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    for k in ["menu", "root", "title"] {
        assert_eq!(s.do_action(key(k)).serial, p.serial, "{k} went through a lock");
    }
}

/// The Resume key, and the resume action, go back to what a menu call left, when the title asked
/// to be returned to; with nothing left they change nothing.
#[test]
fn resume_key_and_action_return_to_the_title() {
    for how in ["key", "action"] {
        let dir = program_disc(true, false);
        let mut s = session_of(&dir, Prefs::default());
        let p = s.start(&Start::Disc);
        assert_eq!(ttn_of(&p), 1);
        s.do_action(Action { kind: "menu".into(), position_sec: 5.0, ..Action::default() });
        let m = s.current();
        assert_eq!(ttn_of(&m), 2, "{how}: the menu was not called");
        let q = if how == "key" { s.do_action(key("resume")) } else { s.do_action(act("resume")) };
        assert!(q.serial > m.serial && ttn_of(&q) == 1, "{how}: {q:?}");
        // It resumes where the viewer was, not at the start.
        let t = q.title.as_ref().unwrap();
        assert!((t.start_sec - 5.0).abs() < 0.5, "{how}: resumed at {}", t.start_sec);
        // And only once.
        let r = if how == "key" { s.do_action(key("resume")) } else { s.do_action(act("resume")) };
        assert_eq!((r.serial, ttn_of(&r)), (q.serial, 1), "{how}: nothing was left to resume");
    }
    // A title that did not ask to be returned to is not.
    let dir = program_disc(false, false);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let m = s.do_action(act("menu"));
    assert_eq!(ttn_of(&m), 2);
    for how in ["key", "action"] {
        let q = if how == "key" { s.do_action(key("resume")) } else { s.do_action(act("resume")) };
        assert_eq!((q.serial, ttn_of(&q)), (m.serial, 2), "{how}: nothing was to be resumed");
    }
}

/// Return does nothing here: a menu stays and a film plays on.
#[test]
fn key_return_changes_nothing() {
    let (_dir, mut s, p) = menu_session();
    s.do_action(key("down"));
    let q = s.do_action(key("return"));
    assert_eq!((q.serial, q.kind.as_str(), lit(&s)), (p.serial, "menu", 3), "{q:?}");
    let dir = program_disc(false, false);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    let q = s.do_action(key("return"));
    assert_eq!((q.serial, q.kind.as_str(), ttn_of(&q)), (p.serial, "title", 1));
}

/// A playlist whose items have streams of their own plays one item at a time.
fn by_item_disc() -> TempDir {
    let mut pls = BTreeMap::new();
    pls.insert("00001".to_string(), build_mpls(1, 0, &[clip_item("00001", 10, 0x1100), clip_item("00002", 10, 0x1101)], &[]));
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![play(1), jump_title(0)]), obj(vec![play(1), jump_title(0)])];
    simple_disc(&objs, &pls, &[hdmv(2)]).dir
}

fn token_of(p: &Presentation) -> String {
    p.media.as_ref().map(|m| m.token.clone()).unwrap_or_default()
}

/// Next and Previous step the items of a playlist that plays item by item, and stop at its ends.
#[test]
fn keys_next_and_prev_step_the_items() {
    let dir = by_item_disc();
    let mut s = session_of(&dir, Prefs::default());
    let first = s.start(&Start::Disc);
    assert_eq!(first.kind, "title", "{first:?}");
    // Before the first item there is none.
    let q = s.do_action(key("prev"));
    assert_eq!((q.serial, token_of(&q)), (first.serial, token_of(&first)), "prev from the first item");
    let second = s.do_action(key("next"));
    assert!(second.serial > first.serial && second.kind == "title", "{second:?}");
    assert_ne!(token_of(&second), token_of(&first), "next did not go to the second item");
    assert_eq!(psr(&s, crate::vm::PSR_PLAY_ITEM), 1);
    // After the last there is none.
    let q = s.do_action(key("next"));
    assert_eq!((q.serial, token_of(&q)), (second.serial, token_of(&second)), "next from the last item");
    let back = s.do_action(key("prev"));
    assert!(back.serial > second.serial, "{back:?}");
    assert_eq!(token_of(&back), token_of(&first), "prev did not go back to the first item");
    assert_eq!(psr(&s, crate::vm::PSR_PLAY_ITEM), 0);
}

/// The chapter action is Next and Previous: it steps items of a playlist that plays by item, and
/// leaves one continuous film as it is (a chapter of a film is a place in it, which the title
/// action's chapter finds).
#[test]
fn action_chapter_steps_items_and_leaves_a_continuous_film() {
    let dir = by_item_disc();
    let mut s = session_of(&dir, Prefs::default());
    let first = s.start(&Start::Disc);
    let second = s.do_action(Action { kind: "chapter".into(), chapter: 1, ..Action::default() });
    assert!(second.serial > first.serial && token_of(&second) != token_of(&first), "{second:?}");
    let back = s.do_action(Action { kind: "chapter".into(), chapter: -1, ..Action::default() });
    assert!(back.serial > second.serial && token_of(&back) == token_of(&first), "{back:?}");
    // A continuous film has the one item.
    let dir = program_disc(false, false);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    for n in [1, -1, 0] {
        let q = s.do_action(Action { kind: "chapter".into(), chapter: n, ..Action::default() });
        assert_eq!((q.serial, token_of(&q)), (p.serial, token_of(&p)), "chapter {n} on a continuous film");
    }
}

/// The title action plays a playlist outside the disc's program, from a chapter when it names one.
#[test]
fn action_title_plays_a_playlist_from_a_chapter() {
    let dir = program_disc(false, false);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let q = s.do_action(Action { kind: "title".into(), ttn: 1, chapter: 2, ..Action::default() });
    assert_eq!((q.kind.as_str(), ttn_of(&q)), ("title", 1), "{q:?}");
    let t = q.title.as_ref().unwrap();
    assert_eq!((t.chapter, t.chapters.len()), (2, 3), "{t:?}");
    assert!((t.start_sec - 4.0).abs() < 0.1 && (q.media.as_ref().unwrap().start_sec - 4.0).abs() < 0.1, "{}", t.start_sec);
    let r = s.do_action(Action { kind: "title".into(), ttn: 1, chapter: 3, ..Action::default() });
    assert!((r.title.as_ref().unwrap().start_sec - 8.0).abs() < 0.1 && r.title.as_ref().unwrap().chapter == 3, "{r:?}");
    // No chapter (or one the playlist hasn't) starts from the beginning.
    for c in [0, 9] {
        let r = s.do_action(Action { kind: "title".into(), ttn: 1, chapter: c, ..Action::default() });
        let t = r.title.as_ref().unwrap();
        assert!(r.serial > q.serial && t.start_sec == 0.0 && t.chapter == 1, "chapter {c}: {t:?}");
    }
    // Another playlist.
    let r = s.do_action(Action { kind: "title".into(), ttn: 2, ..Action::default() });
    assert_eq!(ttn_of(&r), 2, "{r:?}");
    // One the disc doesn't have plays the main feature.
    let r = s.do_action(Action { kind: "title".into(), ttn: 77, ..Action::default() });
    assert!(r.kind == "title" && r.title.is_some(), "{r:?}");
}

/// A film with a second angle: the angle action records the choice (angles are numbered from 1) and
/// plays the angle's clip from where the viewer was.
#[test]
fn action_angle_records_the_choice_and_changes_the_stream() {
    let mut s = new_syn(11);
    s.add_clip("00001", 450000, 60.0);
    s.add_clip("00002", 450000, 60.0);
    let mut it = s.item("00001");
    it.angles = vec!["00002".to_string()];
    s.pl(1, SynPlaylist { items: vec![it], ..Default::default() });
    let dir = into_title_disc(s, &[]);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    let t = p.title.as_ref().expect("a title");
    assert_eq!((t.angles, t.angle), (2, 1), "{t:?}");
    assert!(t.locks.iter().all(|l| l != "angle"));
    let q = s.do_action(Action { kind: "angle".into(), stream: 2, position_sec: 3.0, ..Action::default() });
    assert!(q.serial > p.serial && q.kind == "title", "{q:?}");
    assert_eq!(psr(&s, crate::vm::PSR_ANGLE), 2, "the choice is kept in the register");
    assert_eq!(q.title.as_ref().unwrap().angle, 2);
    assert_ne!(q.media.as_ref().unwrap().files, p.media.as_ref().unwrap().files, "the other angle's clip plays");
    assert!(q.media.as_ref().unwrap().start_sec >= 2.9, "it goes on from where the viewer was: {:?}", q.media);
    // Back to the first.
    let r = s.do_action(Action { kind: "angle".into(), stream: 1, ..Action::default() });
    assert_eq!(r.title.as_ref().unwrap().angle, 1);
    assert_eq!(r.media.as_ref().unwrap().files, p.media.as_ref().unwrap().files);
}

// ------------------------------------------------------------------ secondary streams and 3D

/// Writes a synthetic disc whose first play is title 1: its object runs `cmds` and plays playlist 1.
fn into_title_disc(mut s: SynDisc, cmds: &[crate::mobj::Command]) -> TempDir {
    let mut c = cmds.to_vec();
    c.push(play(1));
    s.objs = vec![obj(vec![jump_title(1)]), obj(c)];
    s.first = hdmv(0);
    s.top = hdmv(0);
    s.titles = vec![hdmv(1)];
    s.shrink().write_folder()
}

/// A one-title disc of one playlist: the title's object runs `cmds` and plays it.
fn syn_film(seed: i64, ss: bool, cmds: &[crate::mobj::Command]) -> TempDir {
    let mut s = new_syn(seed);
    s.add_clip("00001", 450000, 60.0);
    let it = s.item("00001");
    s.pl(1, SynPlaylist { items: vec![it], ss, ..Default::default() });
    into_title_disc(s, cmds)
}

fn media_of(p: &Presentation) -> String {
    format!("{:?}", p.media)
}

/// A disc that chooses secondary streams its film doesn't have has its choice recorded in the player's register;
/// the film asked for is the same as without it, and nothing is mixed in.
#[test]
fn secondary_streams_a_film_doesnt_have_are_recorded_and_not_mixed() {
    use crate::mobj::Command;
    use crate::vm::{PSR_PG, PSR_SECONDARY};
    let plain = syn_film(21, false, &[]);
    let mut s = session_of(&plain, Prefs::default());
    let base = s.start(&Start::Disc);
    assert_eq!(base.kind, "title", "{base:?}");
    assert_eq!(psr(&s, PSR_SECONDARY), 0xffff, "no choice is made on a disc that makes none");
    // SET_SEC_STREAM: video stream 5 shown, audio stream 7 shown, picture-in-picture subtitles 2 shown.
    let set = Command { op: 0x51c0_0006, dst: 0x8000_0005 | 0x4000_0000, src: 0x8007_0000 | 0x4000_0000 | 0x8000 | 0x2000 | 2 };
    let chosen = syn_film(21, false, &[set]);
    let mut s = session_of(&chosen, Prefs::default());
    let p = s.start(&Start::Disc);
    assert_eq!(p.kind, "title", "{p:?}");
    let (sec, pg) = (psr(&s, PSR_SECONDARY), psr(&s, PSR_PG));
    assert_eq!(sec, 0xc000_0507, "secondary video 5 and audio 7, both shown: {sec:#x}");
    assert_eq!((pg >> 16) & 0xfff, 2, "the picture-in-picture subtitles: {pg:#x}");
    assert_eq!((pg >> 30) & 1, 1, "and they are shown: {pg:#x}");
    // What the player is asked to play does not change: the same stream, the primary audio, no
    // second sound, and the subtitles of the picture are not the picture-in-picture ones.
    assert_eq!(media_of(&p), media_of(&base), "the choice changed the media");
    let m = p.media.as_ref().unwrap();
    assert_eq!((m.video, m.audio), (0x1011, base.media.as_ref().unwrap().audio));
    assert!(p.music.is_none() && base.music.is_none(), "a second sound was mixed in");
    let (t, bt) = (p.title.as_ref().unwrap(), base.title.as_ref().unwrap());
    assert_eq!((t.audio_n, t.sub_n, t.audio.len(), t.subtitles.len()), (bt.audio_n, bt.sub_n, bt.audio.len(), bt.subtitles.len()));
    assert_eq!(t.sub_n, -1, "picture-in-picture subtitles are not the film's subtitles");
    // The choice stays recorded after the viewer's own actions.
    s.do_action(Action { kind: "audio".into(), stream: 0, ..Action::default() });
    assert_eq!(psr(&s, PSR_SECONDARY), 0xc000_0507);
}

/// A film with a commentary in its own clip that goes with its first sound only, and a picture in a sub-path with a
/// sound that goes with nothing but that picture. The picture begins 20 s into the film.
fn film_with_seconds(own_clock: bool, cmds: &[crate::mobj::Command]) -> TempDir {
    use crate::mpls::{Pip, PipPlace};
    let mut s = new_syn(31);
    s.add_clip("00001", 450000, 60.0);
    s.add_clip("00002", 450000, 10.0);
    let mut it = s.item("00001");
    it.sec_audio =
        vec![SynSecond { pid: 0x1a00, with: vec![0], ..Default::default() }, SynSecond { pid: 0x1a01, sub: Some(0), ..Default::default() }];
    it.pg = vec!["eng".into()];
    it.pip_pg = vec!["fra".into(), "deu".into()];
    // The film's own subtitles, and the second of the picture's.
    it.sec_video = vec![SynSecond { pid: 0x1b00, sub: Some(0), with: vec![1], with_pg: vec![0, 2] }];
    let m = &s.clips["00002"];
    let sub = SynSubItem { clip: "00002".into(), in_: m.start, out: m.end, sync: (0, 450000 + 20 * 45000), ..Default::default() };
    let sub = SynSubPath { type_: if own_clock { 6 } else { 5 }, repeat: false, items: vec![sub] };
    // On the right half of a 1920 by 1080 picture, at half its own 720 pixels; from 30 s on, too far right.
    let places = vec![PipPlace { time: 450000, x: 960, y: 108, scale: 2 }, PipPlace { time: 450000 + 30 * 45000, x: 1900, y: 0, scale: 1 }];
    let pip = vec![Pip { item: 0, video: 0, timeline: 1, luma_key: None, places }];
    s.pl(1, SynPlaylist { items: vec![it], sub_paths: vec![sub], pip, ..Default::default() });
    into_title_disc(s, cmds)
}

fn second(kind: &str, stream: i64, on: bool, at: f64) -> Action {
    Action { kind: kind.into(), stream, on, position_sec: at, ..Action::default() }
}

/// The viewer mixes a commentary in and takes it out again: the stream is another one, playback goes on from where it
/// was, and the disc's program reads the choice in register 14.
#[test]
fn a_commentary_is_mixed_in_when_the_viewer_asks() {
    use crate::vm::PSR_SECONDARY;
    let dir = film_with_seconds(false, &[]);
    let mut s = session_of(&dir, Prefs::default());
    let base = s.start(&Start::Disc);
    let tv = base.title.as_ref().unwrap();
    assert_eq!(tv.secondary_audio.iter().map(|t| t.n).collect::<Vec<_>>(), [0], "the picture's own sound isn't offered alone");
    assert_eq!((tv.secondary_video.len(), tv.secondary_audio_n, tv.secondary_video_n), (1, None, None), "nothing is on by itself");
    let bm = base.media.as_ref().unwrap();
    assert!(bm.second_audio.is_none() && bm.second_video.is_none());

    let p = s.do_action(second("secondaryAudio", 0, true, 12.0));
    let m = p.media.as_ref().unwrap();
    let a = m.second_audio.as_ref().expect("the commentary");
    assert!((a.audio, a.at) == (0x1a00, 0.0) && a.media.is_none(), "it is in the film's own clip: {a:?}");
    assert_ne!(m.token, bm.token, "another stream");
    assert!((m.start_sec - 12.0).abs() < 0.01, "from where the viewer was: {}", m.start_sec);
    assert_eq!((m.audio, p.title.as_ref().unwrap().secondary_audio_n), (bm.audio, Some(0)));
    assert_eq!(psr(&s, PSR_SECONDARY), 0x4000_ff01, "the disc's program can read it");

    // The second main sound isn't one the disc mixes it into: it falls silent, and comes back with the first.
    let q = s.do_action(Action { kind: "audio".into(), stream: 1, position_sec: 13.0, ..Action::default() });
    assert!(q.media.as_ref().unwrap().second_audio.is_none() && q.title.as_ref().unwrap().secondary_audio.is_empty(), "{q:?}");
    let q = s.do_action(Action { kind: "audio".into(), stream: 0, position_sec: 13.0, ..Action::default() });
    assert!(q.media.as_ref().unwrap().second_audio.is_some());

    let q = s.do_action(second("secondaryAudio", 0, false, 14.0));
    assert_eq!(q.media.as_ref().unwrap().token, bm.token, "the film as it was");
    // One the disc doesn't have, or doesn't let go alone, changes nothing.
    for n in [1, 7, -1] {
        assert_eq!(s.do_action(second("secondaryAudio", n, true, 14.0)).serial, q.serial, "stream {n}");
    }
}

/// Picture in picture comes with the sound the disc gives it, at the place and time the disc says, and goes with it.
#[test]
fn a_second_picture_is_placed_as_the_disc_says() {
    let dir = film_with_seconds(false, &[]);
    let mut s = session_of(&dir, Prefs::default());
    let base = s.start(&Start::Disc);
    let p = s.do_action(second("secondaryVideo", 0, true, 5.0));
    let m = p.media.as_ref().unwrap();
    let v = m.second_video.as_ref().expect("the picture");
    assert_eq!(v.video, 0x1b00);
    assert!((v.at - 20.0).abs() < 0.01, "20 s into the film: {}", v.at);
    assert!((v.x - 0.5).abs() < 1e-6 && (v.y - 0.1).abs() < 1e-6 && (v.width - 0.1875).abs() < 1e-6, "{v:?}");
    let own = v.media.as_ref().expect("a clip of its own");
    assert!((own.duration - 10.0).abs() < 0.01 && own.files != m.files, "{own:?}");
    let a = m.second_audio.as_ref().expect("its sound");
    assert_eq!((a.audio, p.title.as_ref().unwrap().secondary_audio_n), (0x1a01, Some(1)));
    assert!((a.at - v.at).abs() < 1e-6);
    // Later the disc has it at the right edge: it is kept inside the film's picture.
    let p = s.do_action(second("secondaryAudio", 1, false, 40.0));
    let v = p.media.as_ref().unwrap().second_video.as_ref().expect("the picture stays");
    assert!((v.x + v.width - 1.0).abs() < 1e-9 && (v.width - 0.375).abs() < 1e-6, "{v:?}");
    assert!(p.media.as_ref().unwrap().second_audio.is_none());
    let q = s.do_action(second("secondaryVideo", 0, false, 41.0));
    assert_eq!(q.media.as_ref().unwrap().token, base.media.as_ref().unwrap().token);
}

/// Its place is the one it has when it is first seen, whichever clock the disc's times count in.
#[test]
fn a_second_picture_starts_where_it_is_first_seen() {
    use crate::mpls::{Pip, PipPlace, Playlist};
    let places = [(0, 10), (20, 20), (30, 30)].map(|(s, x)| PipPlace { time: s * 45000, x, y: 0, scale: 1 }).to_vec();
    let at = |timeline, main: u32, own: u32| {
        let pip = vec![Pip { timeline, places: places.clone(), ..Default::default() }];
        Playlist { pip, ..Default::default() }.pip_place(0, 0, main * 45000, own * 45000).unwrap().x
    };
    assert_eq!([at(1, 5, 25), at(1, 20, 0), at(1, 40, 0)], [10, 20, 30], "the film's clock");
    assert_eq!([at(2, 5, 25), at(2, 40, 0)], [20, 10], "its own");

    // Turned on 5 s into the film, it begins 20 s into it, after the disc has moved it.
    let mut s = new_syn(31);
    s.add_clip("00001", 450000, 60.0);
    s.add_clip("00002", 450000, 10.0);
    let mut it = s.item("00001");
    it.sec_video = vec![SynSecond { pid: 0x1b00, sub: Some(0), ..Default::default() }];
    let m = &s.clips["00002"];
    let sub = SynSubItem { clip: "00002".into(), in_: m.start, out: m.end, sync: (0, 450000 + 20 * 45000), ..Default::default() };
    let sub = SynSubPath { type_: 5, repeat: false, items: vec![sub] };
    let places = vec![PipPlace { time: 450000, x: 960, y: 0, scale: 2 }, PipPlace { time: 450000 + 15 * 45000, x: 192, y: 0, scale: 2 }];
    let pip = vec![Pip { timeline: 1, places, ..Default::default() }];
    s.pl(1, SynPlaylist { items: vec![it], sub_paths: vec![sub], pip, ..Default::default() });
    let dir = into_title_disc(s, &[]);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let p = s.do_action(second("secondaryVideo", 0, true, 5.0));
    let x = p.media.as_ref().unwrap().second_video.as_ref().expect("the picture").x;
    assert!((x - 0.1).abs() < 1e-6, "{x}");
}

/// The subtitles of picture in picture are offered while it is shown, those that go with it only, and stand in for
/// the film's; without the picture the film's are back.
#[test]
fn a_second_picture_has_its_own_subtitles() {
    use crate::vm::PSR_PG;
    let dir = film_with_seconds(false, &[]);
    let mut s = session_of(&dir, Prefs::default());
    let base = s.start(&Start::Disc);
    let told = |p: &Presentation| {
        let tv = p.title.as_ref().unwrap();
        (tv.subtitles.iter().map(|t| (t.n, t.language.clone(), t.id)).collect::<Vec<_>>(), tv.sub_n)
    };
    let film = (0, "eng".to_string(), 0x1200);
    assert_eq!(told(&base).0, [film.clone()]);
    let choose = |stream: i64, on: bool| Action { kind: "subtitle".into(), stream, on, position_sec: 21.0, ..Action::default() };
    s.do_action(choose(0, true));
    let own = (2, "deu".to_string(), 0x1202);
    let p = s.do_action(second("secondaryVideo", 0, true, 20.0));
    assert_eq!(told(&p), (vec![film.clone(), own], 0), "the film's stay on");
    assert_eq!(told(&s.do_action(choose(2, true))).1, 2);
    assert_eq!(psr(&s, PSR_PG), 0xc003_0001, "the disc's program can read both");
    // It holds through a new stream, and ends with the picture.
    let p = s.do_action(Action { kind: "audio".into(), stream: 1, position_sec: 22.0, ..Action::default() });
    assert_eq!(told(&p).1, 2);
    let p = s.do_action(second("secondaryVideo", 0, false, 23.0));
    assert_eq!(told(&p), (vec![film], 0));
}

/// A picture on its own clock begins where it is turned on, and stays there when something else changes.
#[test]
fn a_picture_on_its_own_clock_begins_when_it_is_turned_on() {
    let dir = film_with_seconds(true, &[]);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let at = |p: &Presentation| p.media.as_ref().unwrap().second_video.as_ref().unwrap().at;
    let p = s.do_action(second("secondaryVideo", 0, true, 33.0));
    assert!((at(&p) - 33.0).abs() < 0.01, "{}", at(&p));
    let p = s.do_action(Action { kind: "audio".into(), stream: 1, position_sec: 36.0, ..Action::default() });
    assert!((at(&p) - 33.0).abs() < 0.01, "it goes on: {}", at(&p));
}

/// The disc's own program turns the second streams on (SET_SEC_STREAM), and says how large the picture is.
#[test]
fn the_disc_turns_its_second_streams_on() {
    use crate::mobj::Command;
    // Video 1 at its own size and shown, audio 2 shown.
    let set = Command { op: 0x51c0_0006, dst: 0xc081_0001, src: 0xc002_0000 };
    let dir = film_with_seconds(false, &[set]);
    let mut s = session_of(&dir, Prefs::default());
    let p = s.start(&Start::Disc);
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.second_audio.as_ref().map(|a| a.audio), Some(0x1a01), "{m:?}");
    assert!((m.second_video.as_ref().unwrap().width - 0.375).abs() < 1e-6, "the size it asked for, not the table's half");
}

/// What the disc forbids stays as it is, and the viewer is told; with the locks turned off it is done.
#[test]
fn second_streams_obey_the_discs_locks() {
    let dir = film_with_seconds(false, &[]);
    for (ignore, lock) in [(false, "secondaryAudio"), (true, "secondaryAudio"), (false, "secondaryVideoChange")] {
        let mut s = session_of(&dir, Prefs { ignore_locks: ignore, ..Prefs::default() });
        let mut p = s.start(&Start::Disc);
        p.title.as_mut().unwrap().locks = vec![lock.into()];
        s.current_for_test(p);
        let q = s.do_action(second("secondaryAudio", 0, true, 3.0));
        let on = q.media.as_ref().unwrap().second_audio.is_some();
        assert_eq!(on, ignore || lock != "secondaryAudio", "{lock}, ignoring locks: {ignore}");
        assert_eq!(q.reason.contains("doesn't allow"), !on, "{}", q.reason);
    }
}

/// The placement table of a damaged disc: names of places outside the file, and one long table named again and again.
#[test]
fn a_damaged_placement_table_costs_only_itself() {
    use crate::mpls::{MAX_PIP_PLACES, Pip, PipPlace, parse_playlist};
    let mut s = new_syn(32);
    s.add_clip("00001", 450000, 60.0);
    let it = s.item("00001");
    let one = Pip { places: vec![PipPlace { time: 0, x: 4095, y: 4095, scale: 15 }; 3], ..Default::default() };
    let p = SynPlaylist { items: vec![it], pip: vec![one], ..Default::default() };
    let good = s.mpls(&p);
    let pl = parse_playlist(1, &good).unwrap();
    assert_eq!((pl.pip.len(), pl.pip[0].places.len(), pl.warnings.len()), (1, 3, 0));
    assert_eq!(pl.pip[0].places[0].x, 4095);
    for cut in 1..40 {
        let pl = parse_playlist(1, &good[..good.len() - cut]).unwrap();
        assert!(pl.items.len() == 1 && !pl.warnings.is_empty(), "cut by {cut}");
    }
    // Sixty tables of a thousand places.
    let many = Pip { places: vec![PipPlace::default(); 1000], ..Default::default() };
    let p = SynPlaylist { pip: vec![many; 60], ..p };
    let pl = parse_playlist(1, &s.mpls(&p)).unwrap();
    assert!(pl.pip.iter().map(|p| p.places.len()).sum::<usize>() <= MAX_PIP_PLACES);
    assert_eq!(pl.warnings.len(), 1);
}

/// A playlist with a 3D dependent view plays its 2D view: the same stream as without the 3D table,
/// the player reports 2D output, and a disc's request for 3D output is declined.
#[test]
fn a_3d_playlist_plays_its_2d_view() {
    use crate::mobj::Command;
    use crate::vm::PSR_STEREO_STATUS;
    let flat = syn_film(31, false, &[]);
    let mut s = session_of(&flat, Prefs::default());
    assert!(!s.info().stereo_3d);
    let base = s.start(&Start::Disc);
    assert_eq!(base.kind, "title", "{base:?}");
    // SET_OUTPUT_MODE: the disc asks for 3D.
    let ask = Command { op: 0x3180_000a, dst: 1, src: 0 };
    let solid = syn_film(31, true, &[ask]);
    let mut s = session_of(&solid, Prefs::default());
    let info = s.info();
    assert!(info.stereo_3d, "the disc is said to be 3D: {info:?}");
    assert!(s.disc().playlist(1).is_some_and(|p| p.stereo3d), "the playlist is the 3D one");
    let p = s.start(&Start::Disc);
    assert_eq!(p.kind, "title", "{p:?}");
    assert_eq!(psr(&s, PSR_STEREO_STATUS), 0, "3D output was turned on");
    assert_eq!(media_of(&p), media_of(&base), "the 3D playlist plays something other than the 2D view");
    let m = p.media.as_ref().unwrap();
    assert_eq!((m.container.as_str(), m.kind.as_str(), m.video), ("mpegts", "clip", 0x1011), "{m:?}");
    assert_eq!(m.segments.len(), 1, "one stream: the dependent view is not a second one");
    assert_eq!(p.title.as_ref().map(|t| t.duration), base.title.as_ref().map(|t| t.duration));
}

// ------------------------------------------------------------------ the player's region and age

/// A disc for region B viewers of 13 and over. The first play is title 1, whose program reads the
/// player's registers: a player of another region (PSR 20 is not B) plays playlist 3, the disc's
/// region notice; a viewer under 13 (PSR 13 below 13) plays playlist 2, a restricted notice; everyone
/// else plays playlist 1, the film.
fn region_and_age_disc() -> TempDir {
    use crate::mobj::Command;
    let mut pls = BTreeMap::new();
    for (n, clip) in [("00001", "00001"), ("00002", "00002"), ("00003", "00002")] {
        pls.insert(n.to_string(), build_mpls(1, 0, &[clip_item(clip, 10, 0x1100)], &[]));
    }
    let title = vec![
        Command { op: 0x4840_0300, dst: 0x8000_0000 | 20, src: 2 }, // NE PSR20, 2: another region than B
        play(3),
        Command { op: 0x4840_0700, dst: 0x8000_0000 | 13, src: 13 }, // LT PSR13, 13: under 13
        play(2),
        play(1),
    ];
    let objs = vec![obj(vec![jump_title(1)]), obj(vec![play(1), jump_title(0)]), obj(title)];
    simple_disc(&objs, &pls, &[hdmv(2)]).dir
}

/// The viewer's region and age reach the player's registers as the format codes them: PSR 20 holds the
/// region's bit (A = 1, B = 2, C = 4; none chosen is A) and PSR 13 the age (none chosen is 255, no limit).
#[test]
fn region_and_age_reach_the_player_registers() {
    use crate::vm::{PSR_PARENTAL, PSR_REGION};
    let dir = region_and_age_disc();
    for (region, age, want_region, want_age) in [(2, 16, 2, 16), (1, 0, 1, 255), (4, 7, 4, 7), (0, 0, 1, 255)] {
        let s = session_of(&dir, Prefs { bluray_region: region, bluray_age: age, ..Prefs::default() });
        assert_eq!((psr(&s, PSR_REGION), psr(&s, PSR_PARENTAL)), (want_region, want_age), "region {region}, age {age}");
    }
}

/// A disc's program sees the viewer's region and age: it plays the film for its own region and a viewer
/// old enough, its region notice for another region, and its restricted notice for a viewer under its limit.
#[test]
fn a_discs_program_branches_on_the_region_and_age() {
    let dir = region_and_age_disc();
    for (region, age, want, why) in [
        (2, 18, 1, "region B, 18: the film"),
        (2, 13, 1, "region B, at the limit: the film"),
        (2, 0, 1, "region B, no age set: the film"),
        (2, 12, 2, "region B, under the limit: the restricted notice"),
        (1, 18, 3, "region A: the region notice"),
        (4, 18, 3, "region C: the region notice"),
        (0, 18, 3, "no region chosen is A: the region notice"),
        (1, 12, 3, "another region is refused before the age is looked at"),
    ] {
        let mut s = session_of(&dir, Prefs { bluray_region: region, bluray_age: age, ..Prefs::default() });
        let p = s.start(&Start::Disc);
        assert_eq!((p.kind.as_str(), ttn_of(&p)), ("title", want), "{why}: {p:?}");
    }
}

/// What a disc's Java program prints may name a film, a file or a person: the log gets the fault and nothing else.
#[test]
fn the_log_gets_no_words_of_a_java_program() {
    use crate::session::{asked_for, fault_in};
    let fault = "java.lang.NullPointerException: no scene /home/someone/A Film.jar";
    assert_eq!(fault_in(fault).as_deref(), Some("java.lang.NullPointerException"));
    assert_eq!(fault_in("\tat com.disc.Menu.run(Menu.java:12)").as_deref(), Some("at com.disc.Menu.run"));
    for l in ["Now playing A Film", "opening /home/someone/disc", "at home", "Error", ""] {
        assert_eq!(fault_in(l), None, "{l}");
    }
    let e = |kind: &str, args: &[&str]| JavaEvent { kind: kind.into(), args: args.iter().map(|a| (*a).into()).collect() };
    assert_eq!(asked_for(&e("play", &["800", "0", "-1", "12.5"])), "the Java program asks: play 800 0 -1 12.5");
    assert_eq!(asked_for(&e("appfailed", &["A Film", "/data/x"])), "the Java program asks: appfailed");
}
