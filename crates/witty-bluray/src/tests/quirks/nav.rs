//! Go `quirks_test.go`, the navigator: resume, button jumps, loops, playlist modes, streams.

use crate::mobj::{Command, MovieObject};
use crate::mpls::Mark;
use crate::nav::{Nav, NavOptions, StepKind};
use crate::open::Disc;
use crate::synth::*;
use crate::vm::{PSR_AUDIO, PSR_BACKUP_TITLE, PSR_CHAPTER, PSR_TITLE, RegisterOptions};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A small disc, its folder kept alive beside it.
fn disc(objs: &[MovieObject], pls: &[(&str, Vec<u8>)], titles: &[crate::index::IndexObject]) -> (Arc<Disc>, TempDir) {
    let map: BTreeMap<String, Vec<u8>> = pls.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let td = simple_disc(objs, &map, titles);
    (Arc::new(td.disc), td.dir)
}

fn obj(cmds: Vec<Command>) -> MovieObject {
    MovieObject { commands: cmds, ..Default::default() }
}

fn cmd(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

#[test]
fn resume_keeps_choices() {
    let objs = vec![
        obj(vec![jump_title(1)]),                                                                             // first play
        obj(vec![play(2)]),                                                                                   // top menu
        MovieObject { resume_intention: true, commands: vec![play(1), jump_title(0)], ..Default::default() }, // the film
        obj(vec![play(1), jump_title(0)]),                                                                    // a film with no resume
        MovieObject { menu_call_mask: true, commands: vec![play(1), jump_title(0)], ..Default::default() },   // a warning
    ];
    let (d, _dir) = disc(
        &objs,
        &[("00001", build_mpls(1, 0, &one_item(), &[])), ("00002", build_mpls(1, 0, &one_item(), &[]))],
        &[hdmv(2), hdmv(3), hdmv(4)],
    );
    let mut n = Nav::new(d, NavOptions::default());
    let st = n.start();
    assert!(st.playlist.as_ref().is_some_and(|p| p.number == 1) && st.title == 1, "start: {st:?}");
    n.set_time(0, 45000 * 5);
    n.registers_mut().gpr[7] = 1;
    let st = n.menu_call();
    assert!(st.playlist.as_ref().is_some_and(|p| p.number == 2) && st.title == 0, "menu: {st:?}");
    // A setup menu changes a general register and the audio stream.
    n.registers_mut().gpr[7] = 2;
    n.set_audio(2);
    let st = n.resume();
    assert!(st.playlist.as_ref().is_some_and(|p| p.number == 1) && st.time == 45000 * 5 && st.title == 1, "resume: {st:?}");
    let r = n.registers();
    assert!(
        r.gpr[7] == 2 && r.psr[PSR_AUDIO] == 2 && r.psr[PSR_TITLE] == 1 && r.psr[PSR_BACKUP_TITLE] == 0xffff,
        "after resume: GPR7 {} audio {} title {}",
        r.gpr[7],
        r.psr[PSR_AUDIO],
        r.psr[PSR_TITLE]
    );
    // No resume intention: the film ends at the menu call.
    n.play_title(2);
    n.menu_call();
    let st = n.resume();
    assert_eq!(st.kind, StepKind::Stay, "resume without intention: {st:?}");
    // A masked menu key does nothing.
    n.play_title(3);
    let st = n.menu_call();
    assert!(st.kind == StepKind::Stay && n.registers().psr[PSR_TITLE] == 3, "masked menu: {st:?}");
}

#[test]
fn button_jumps_and_calls() {
    let objs = vec![obj(vec![jump_title(0)]), obj(vec![play(2)]), obj(vec![play(1), jump_title(0)]), obj(vec![cmd(0x0104_0000, 0, 0)])];
    let (d, _dir) =
        disc(&objs, &[("00001", build_mpls(1, 0, &one_item(), &[])), ("00002", build_mpls(1, 0, &one_item(), &[]))], &[hdmv(2)]);
    let mut n = Nav::new(d.clone(), NavOptions::default());
    n.start();
    let st = n.press_button(&[jump_object(2)]);
    assert!(st.kind == StepKind::Play && st.playlist.as_ref().is_some_and(|p| p.number == 1), "JUMP_OBJECT from a button: {st:?}");
    // Jumping to a title forgets what could be resumed.
    let mut n = Nav::new(d, NavOptions::default());
    n.start();
    n.press_button(&[jump_title(1)]);
    let st = n.resume();
    assert_eq!(st.kind, StepKind::Stay, "resume after a jump: {st:?}");
}

#[test]
fn loop_detection() {
    let objs = vec![
        obj(vec![jump_title(0)]),
        obj(vec![play(1), cmd(0x2081_0000, 0, 0)]), // a looping menu
        obj(vec![play(1), play(2)]),                // a menu that moves on
    ];
    let (d, _dir) =
        disc(&objs, &[("00001", build_mpls(1, 0, &one_item(), &[])), ("00002", build_mpls(1, 0, &one_item(), &[]))], &[hdmv(2)]);
    let mut n = Nav::new(d, NavOptions::default());
    let st = n.start();
    assert!(n.loops_at_end(Some(&st)), "a menu that plays itself again should loop");
    let st = n.play_title(1);
    assert!(!n.loops_at_end(Some(&st)), "a playlist followed by something else should not loop");
}

fn item(clip: &str, in_: u32, out: u32, audio: u16) -> TestItem {
    TestItem { clip: clip.into(), in_, out, audio: vec![audio], ..Default::default() }
}

#[test]
fn playlist_modes() {
    let items =
        vec![item("00001", 45000, 45000 * 2, 0x1100), item("00002", 45000, 45000 * 2, 0x1100), item("00001", 45000 * 2, 45000 * 3, 0x1100)];
    let objs = vec![obj(vec![play(1), jump_title(0xffff)]), obj(vec![play(1)])];
    for (name, mode, count, distinct, plays) in [("random", 2u8, 5u16, false, 5), ("shuffle", 3, 3, true, 3)] {
        let (d, _dir) = disc(&objs, &[("00001", build_mpls(mode, count, &items, &[]))], &[]);
        let mut n = Nav::new(d, NavOptions::default());
        let seed = Mutex::new(0.0f64);
        n.registers_mut().rand = Some(Arc::new(move || {
            let mut s = seed.lock().expect("lock");
            *s += 0.37;
            *s - s.floor()
        }));
        let mut st = n.start();
        let mut seen = std::collections::BTreeSet::new();
        let mut got = 0;
        while st.kind == StepKind::Play && st.playlist.as_ref().is_some_and(|p| p.number == 1) && got < 50 && st.item_only {
            got += 1;
            seen.insert(st.item);
            if got == plays {
                break;
            }
            st = n.playlist_ended();
        }
        assert!(got == plays && !(distinct && seen.len() != 3), "{name}: {got} plays, items {seen:?}");
    }
    // Stills: a held item plays alone and says for how long.
    let still = vec![
        TestItem { clip: "00001".into(), in_: 45000, out: 45000 * 2, still: 1, secs: 7, audio: vec![0x1100], ..Default::default() },
        TestItem { clip: "00001".into(), in_: 45000 * 2, out: 45000 * 3, still: 2, audio: vec![0x1100], ..Default::default() },
    ];
    let (d, _dir) = disc(&objs, &[("00001", build_mpls(1, 0, &still, &[]))], &[]);
    let mut n = Nav::new(d, NavOptions::default());
    let st = n.start();
    assert!(st.item_only && st.still_sec == 7.0, "timed still: {st:?}");
    let st = n.playlist_ended();
    assert!(st.item == 1 && st.still_sec == -1.0, "held still: {st:?}");
    let back = n.skip_item(-1);
    assert!(back.as_ref().is_some_and(|b| b.item == 0), "slideshow back: {back:?}");
    // Items with different streams cannot share one stream.
    let mixed = vec![item("00001", 45000, 45000 * 2, 0x1100), item("00002", 45000, 45000 * 2, 0x1101)];
    let (d, _dir) = disc(&objs, &[("00001", build_mpls(1, 0, &mixed, &[]))], &[]);
    assert!(Nav::new(d, NavOptions::default()).start().item_only, "items with different streams should play one at a time");
    let (d, _dir) = disc(&objs, &[("00001", build_mpls(1, 0, &one_item(), &[]))], &[]);
    assert!(!Nav::new(d, NavOptions::default()).start().item_only, "a plain playlist plays whole");
}

#[test]
fn stream_selection_and_chapters() {
    let objs = vec![obj(vec![play(1)]), obj(vec![play(1)])];
    let marks = vec![
        Mark { type_: 1, item: 0, time: 45000, ..Default::default() },
        Mark { type_: 2, item: 0, time: 45000 * 2, ..Default::default() },
        Mark { type_: 1, item: 0, time: 45000 * 3, ..Default::default() },
    ];
    let (d, _dir) = disc(&objs, &[("00001", build_mpls(1, 0, &one_item(), &marks))], &[]);
    let mut n = Nav::new(d.clone(), NavOptions { registers: RegisterOptions { audio_lang: "eng".into(), ..Default::default() } });
    n.start();
    let r = n.registers();
    assert!(r.psr[PSR_AUDIO] == 1 && r.psr[PSR_CHAPTER] == 1, "audio {} chapter {}", r.psr[PSR_AUDIO], r.psr[PSR_CHAPTER]);
    // A chapter counts entry marks only.
    let pl = d.playlist(1).expect("playlist 1").clone();
    n.play_playlist(&pl, 0, 45000 * 4);
    assert_eq!(n.registers().psr[PSR_CHAPTER], 2, "chapter");
    // A stream number the item lacks is replaced.
    n.set_audio(9);
    n.play_playlist(&pl, 0, 0);
    assert_eq!(n.registers().psr[PSR_AUDIO], 1, "audio");
}

/// (New) The `Disc` wrappers for menus and subtitles refuse a clip the disc has no information on,
/// and read a clip that has no such stream as empty.
#[test]
fn disc_wrappers_refuse_unknown_clips() {
    let (d, _dir) = disc(&[obj(vec![play(1)])], &[("00001", build_mpls(1, 0, &one_item(), &[]))], &[]);
    assert!(d.load_menu("99999", 0x1400, 0).is_err());
    assert!(d.subtitles("99999", 0x1200, 0, 100).is_err());
    assert!(d.subtitles_in("99999", 0x1200, 0, 0, 100).is_err());
    assert!(d.text_subtitles("99999", 0x1800, 1).is_err());
    // A clip the disc has, with no menu in it, gives a menu of nothing (or an error), never a panic.
    let _ = d.load_menu("00001", 0x1400, 0);
    let _ = d.subtitles("00001", 0x1200, 0, 45000 * 10);
    let _ = d.text_subtitles("00001", 0x1800, 1);
}
