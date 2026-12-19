// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What ordinary retail discs do that the ranking once took for something else. Each disc here
//! is synthetic: it has the structure that an image of a physical disc showed the engine getting
//! wrong, and nothing of the disc's.

use crate::heuristics::{CLASS_MENU, Flag, RankOptions};
use crate::mobj::MovieObject;
use crate::synth::*;

/// A film in one clip, a logo before it, and the top menu's playlist, which plays one clip of
/// half a minute twelve times over under its menu graphics, as discs loop a menu's background.
fn menu_loop_disc() -> SynDisc {
    let mut s = new_syn(41);
    s.add_clip("00005", 10 * SEC, 5172.0);
    s.add_clip("00002", 10 * SEC, 26.0);
    s.add_clip("00001", 10 * SEC, 33.0);
    let items = s.items(&["00005"]);
    let marks = syn_chapters(&items, 260.0);
    s.pl(2, SynPlaylist { items, marks, ..Default::default() });
    let items = s.items(&["00002"]);
    s.pl(0, SynPlaylist { items, ..Default::default() });
    let mut lp = Vec::new();
    for _ in 0..12 {
        let mut it = s.item("00001");
        it.ig = true;
        lp.push(it);
    }
    s.pl(1, SynPlaylist { items: lp, ..Default::default() });
    s.objs = vec![
        MovieObject { commands: vec![play(2), jump_title(0)], ..Default::default() }, // title 1: the film, then the menu
        MovieObject { commands: vec![play(0), jump_title(0)], ..Default::default() }, // first play: the logo
        MovieObject { commands: vec![play(1)], ..Default::default() },                // the top menu
    ];
    s.first = hdmv(1);
    s.top = hdmv(2);
    s.titles = vec![hdmv(0)];
    s
}

/// A menu's looping background is not a decoy, and a disc with one is not called copy-protected
/// or damaged.
#[test]
fn menu_loop_is_not_a_decoy() {
    let d = menu_loop_disc().open();
    let r = d.analyze(&RankOptions::default());
    assert!(
        r.main == Some(2) && r.decoys.is_empty(),
        "main {:05} with decoys {:?}, want 00002 and none\n{}",
        crate::tests::Pl(r.main),
        r.decoys,
        r.explain()
    );
    let c = r.candidate(1);
    assert!(c.is_some_and(|c| c.class == CLASS_MENU && c.flags.has(Flag::MENU) && !c.flags.has(Flag::DECOY)), "the menu's playlist: {c:?}");
    for w in &r.warnings {
        assert!(!w.contains("decoy") && !w.contains("protection"), "warned: {w}");
    }
    assert_eq!(r.confidence_label, "high", "confidence {} ({:.2}): {:?}", r.confidence_label, r.confidence, r.why);
}

/// Menu graphics don't excuse a decoy: a long playlist that replays its clips is still one,
/// whatever streams it claims.
#[test]
fn long_repeating_playlist_with_graphics_is_still_a_decoy() {
    let mut s = new_syn(42);
    let film = s.film(8, 600.0, Evidence { carry: true, ..Default::default() });
    s.feature(800, &film);
    let mut items = Vec::new();
    for _ in 0..3 {
        for n in &film {
            let mut it = s.item(n);
            it.ig = true;
            items.push(it);
        }
    }
    s.pl(801, SynPlaylist { items, ..Default::default() });
    let r = s.open().analyze(&RankOptions::default());
    assert!(r.main == Some(800) && r.decoys == [801], "main {:05}, decoys {:?}\n{}", crate::tests::Pl(r.main), r.decoys, r.explain());
}
