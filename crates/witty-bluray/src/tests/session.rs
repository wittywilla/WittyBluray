// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `bdsession/encrypted_test.go` and `pointer_test.go`, and the session's own checks that Go had
//! no test for: the disc's locks, the keys of a menu, the pictures drawn from it and the size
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
/// is no session to ask anything of (Go's refused session answered each call with the refusal).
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
    assert_eq!(s.nav_mut().registers().psr[crate::vm::PSR_AUDIO], 1, "the audio register went with the refused action");
    for k in ["subtitle", "angle", "chapter"] {
        assert!(s.do_action(act(k)).reason.contains("doesn't allow"), "{k}");
    }
    // The viewer turned the locks off: the same action goes through (the stream is rebuilt).
    let mut s = session_of(&dir, Prefs { ignore_locks: true, ..Prefs::default() });
    let p = s.start(&Start::Disc);
    assert!(p.title.as_ref().unwrap().locks.iter().any(|x| x == "audio"), "locks are reported either way");
    let q = s.do_action(Action { kind: "audio".into(), stream: 1, ..Action::default() });
    assert!(q.serial > p.serial && !q.reason.contains("doesn't allow"), "{q:?}");
    assert_eq!(s.nav_mut().registers().psr[crate::vm::PSR_AUDIO], 2);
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
        let png = s.art(v.art, kind, n, f).unwrap_or_else(|| panic!("{kind}"));
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{kind}");
    }
    assert!(
        s.art(v.art, "effect", 1, 0).is_none() && s.art(v.art, "highlight", 5, 0).is_none() && s.art(v.art, "highlight", 2, 257).is_none()
    );
    assert!(s.art(v.art + 1000, "overlay", 0, 0).is_none() && s.art(v.art, "nonsense", 0, 0).is_none());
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
    assert!(s.art(key, "overlay", 0, 0).is_none(), "a menu wider than 3840 was drawn");
    let mut uhd = test_menu();
    (uhd.width, uhd.height) = (3840, 2160);
    let mut q = Presentation { serial: 3, ..Presentation::default() };
    s.core().menu_view(&mut q, &Arc::new(uhd), false, 0);
    assert_eq!(&s.art(q.menu.unwrap().art, "overlay", 0, 0).unwrap()[..4], b"\x89PNG");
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

/// Go's isHDR and the picture's height: HEVC with an HDR transfer or BT.2020 colours is HDR; the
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
    l.say("appfailed", &["0", "boom"]);
    eventually("the fallback", || s.current().bdj.is_none() && s.current().reason.contains("could not run (boom)"));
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

/// BIM-224: Java that nobody watches is ended (after 3 minutes in use; here, a fraction of a second),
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
