//! The navigator's fuzzers: programs that call themselves, and programs of any shape.

use crate::index::{Index, IndexObject, ObjectKind, Title};
use crate::mobj::{Command, MovieObject};
use crate::mpls::{PlayItem, Playlist};
use crate::nav::{Nav, NavOptions, StepKind};
use crate::open::Disc;
use crate::synth::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

fn nav_disc(objs: Vec<MovieObject>) -> Arc<Disc> {
    let first = IndexObject { kind: ObjectKind::Hdmv, movie_object: 0, ..Default::default() };
    let mut playlists = BTreeMap::new();
    playlists.insert(
        1,
        Arc::new(Playlist { number: 1, items: vec![PlayItem { clip: "00001".into(), ..Default::default() }], ..Default::default() }),
    );
    Arc::new(Disc {
        index: Index {
            first_play: first.clone(),
            top_menu: first.clone(),
            titles: vec![Title { object: first, ..Default::default() }],
            ..Default::default()
        },
        movie_objects: objs,
        playlists,
        ..Default::default()
    })
}

/// A disc's program jumping to its own first-play title recursed until the stack overflowed,
/// which ends the whole server: unlike a panic it can't be recovered, so a single crafted disc
/// image took everything down.
#[test]
fn nav_programs_cant_recurse() {
    for (name, op, dst) in [
        ("jump to first play", 0x2181_0000, 0xffff),
        ("jump to top menu", 0x2181_0000, 0),
        ("jump to title 1", 0x2181_0000, 1),
        ("call title 1", 0x2183_0000, 1),
        ("call first play", 0x2183_0000, 0xffff),
    ] {
        let mut n = Nav::new(
            nav_disc(vec![MovieObject { commands: vec![Command { op, dst, src: 0 }], ..Default::default() }]),
            NavOptions::default(),
        );
        let st = n.start();
        assert_eq!(st.kind, StepKind::Stop, "{name}: {st:?}, want a stop");
    }
}

fn cmds_of(b: &[u8]) -> Vec<Command> {
    b.chunks_exact(12)
        .take(64)
        .map(|c| Command {
            op: u32::from_be_bytes([c[0], c[1], c[2], c[3]]),
            dst: u32::from_be_bytes([c[4], c[5], c[6], c[7]]),
            src: u32::from_be_bytes([c[8], c[9], c[10], c[11]]),
        })
        .collect()
}

/// Running a disc's programs must always come back, however they are written. The last byte of
/// an input picks the script of presses and ends that drives it.
#[test]
fn fuzz_nav() {
    let a = vec![0x21, 0x81, 0, 0, 0, 0, 0xff, 0xff, 0, 0, 0, 0, 0x20, 0x81, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let b = vec![0x22, 0x80, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0x21, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let seeds: Vec<Vec<u8>> = vec![[&a[..], &[0u8][..]].concat(), [&b[..], &[3u8][..]].concat()];
    fuzz_run(&seeds, 2000, |input| {
        let (b, script) = match input.split_last() {
            Some((s, b)) => (b.to_vec(), *s),
            None => (Vec::new(), 0),
        };
        let cmds = cmds_of(&b);
        let d = nav_disc(vec![
            MovieObject { commands: cmds.clone(), ..Default::default() },
            MovieObject { commands: cmds.clone(), ..Default::default() },
        ]);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut n = Nav::new(d, NavOptions::default());
            n.start();
            for _ in 0..script % 8 {
                n.press_button(&cmds);
                n.playlist_ended();
                n.menu_call();
                n.resume();
                n.nav_timer_fired();
                n.play_title(i64::from(script));
            }
            let _ = tx.send(());
        });
        // A panic in the thread drops the sender, which shows up here as a disconnect.
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(()) => {}
            Err(e) => panic!("a disc's program never came back: {e}"),
        }
    });
}
