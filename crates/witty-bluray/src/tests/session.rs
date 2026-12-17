// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `bdsession/encrypted_test.go` and `pointer_test.go`, and the session's own checks that Go had
//! no test for: the disc's locks, the keys of a menu, the pictures drawn from it and the size
//! refusals before anything is drawn.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use witty_disc_session::{Action, Bdj, BdjPoll, MSG_BLURAY_PROTECTED, Prefs, Presentation, Session, Start, is_protected};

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
    s.menu_view(&mut p, &menu, false, 0);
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
    s.menu_view(&mut q, &big, false, 0);
    let key = q.menu.unwrap().art;
    assert!(s.art(key, "overlay", 0, 0).is_none(), "a menu wider than 3840 was drawn");
    let mut uhd = test_menu();
    (uhd.width, uhd.height) = (3840, 2160);
    let mut q = Presentation { serial: 3, ..Presentation::default() };
    s.menu_view(&mut q, &Arc::new(uhd), false, 0);
    assert_eq!(&s.art(q.menu.unwrap().art, "overlay", 0, 0).unwrap()[..4], b"\x89PNG");
}

// ------------------------------------------------------------------ the Java seam

/// Keeps what was sent to the applications.
#[derive(Default)]
struct SentHost {
    sent: Arc<Mutex<Vec<String>>>,
    kicks: Arc<AtomicUsize>,
}

impl JavaHost for SentHost {
    fn send(&mut self, line: &str) {
        self.sent.lock().unwrap().push(line.to_string());
    }
    fn kick(&self) {
        self.kicks.fetch_add(1, Ordering::SeqCst);
    }
}

struct NoPoll;

impl Bdj for NoPoll {
    fn poll(&self, since: i64, _wait: Duration) -> BdjPoll {
        BdjPoll { change: since, ..BdjPoll::default() }
    }
    fn frame(&self) -> Option<Vec<u8>> {
        None
    }
}

#[test]
fn taps_reach_only_applications_that_take_a_pointer() {
    let dir = film_disc(0);
    let mut s = session_of(&dir, Prefs::default());
    s.start(&Start::Disc);
    let host = SentHost::default();
    let (sent, kicks) = (host.sent.clone(), host.kicks.clone());
    s.attach_java(Box::new(host), Arc::new(NoPoll));
    s.java_on_screen(true);
    assert!(s.bdj().is_some());
    let tap = Action { kind: "pointer".into(), x: 960, y: 540, ..Action::default() };
    let p = s.do_action(tap.clone()); // a tap during a Java menu is the applications' to handle
    assert!(p.bdj.is_some());
    assert!(sent.lock().unwrap().is_empty(), "sent {:?} to applications that take no pointer", sent.lock().unwrap());
    s.java_event(&JavaEvent { kind: "pointer".into(), args: vec!["1".into()] });
    assert!(s.current().bdj.unwrap().pointer && kicks.load(Ordering::SeqCst) > 0, "the player hears that the applications take a pointer");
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
