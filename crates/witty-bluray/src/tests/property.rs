// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Properties of the ranking that must hold whatever the disc: decoys added to a disc never
//! change which playlist is the feature, and neither does giving the playlists other numbers.

use std::time::Instant;

use crate::heuristics::{Flag, RankOptions};
use crate::mobj::MovieObject;
use crate::open::open_source;
use crate::synth::*;

/// A film with some evidence of its order and a few extras; returns the feature's playlist
/// number.
fn property_disc(seed: i64) -> (SynDisc, Vec<String>, i32) {
    let mut rnd = Rnd::new(seed);
    let mut s = new_syn(seed);
    let evs = [
        Evidence { carry: true, ..Default::default() },
        Evidence { layout: true, ..Default::default() },
        Evidence { carry: true, layout: true, ..Default::default() },
        Evidence { numbered: true, ..Default::default() },
        Evidence { carry: true, numbered: true, ..Default::default() },
    ];
    let ev = evs[rnd.intn(5)];
    s.folder_like = !ev.layout;
    let film = s.film(6 + rnd.intn(18), 200.0 + 400.0 * rnd.float64(), ev);
    let feature = 1 + rnd.intn(1500) as i32;
    s.feature(feature, &film);
    s.extras(3000);
    (s, film, feature)
}

#[test]
fn adding_decoys_never_changes_the_feature() {
    let kinds = ["permute", "repeat", "subset", "dust", "missing"];
    for seed in 1..=40i64 {
        let (mut s, film, feature) = property_disc(seed);
        let got = s.open().analyze(&RankOptions::default()).main;
        assert_eq!(got, Some(feature), "seed {seed}: before any decoy the main is {}, want {feature:05}", crate::tests::Pl(got));
        let mut rnd = Rnd::new(seed * 7919);
        let mut from = 0;
        for round in 0..3 {
            let mix: Vec<&str> = (0..1 + rnd.intn(4)).map(|_| kinds[rnd.intn(kinds.len())]).collect();
            let n = 1 + rnd.intn(150);
            s.decoys(&film, n, from, &mix);
            from += n as i32 + 1;
            let r = s.open().analyze(&RankOptions::default());
            assert_eq!(
                r.main,
                Some(feature),
                "seed {seed}, round {round}: {n} decoys of {mix:?} changed the main from {feature:05} to {:05}\n{}",
                crate::tests::Pl(r.main),
                r.explain()
            );
            let c = r.candidate(feature).expect("the feature");
            assert!(!c.flags.has(Flag::DECOY) && !c.flags.has(Flag::SHUFFLED), "seed {seed}: the feature is flagged {}", c.flags);
            for e in &r.editions {
                assert!(e.main, "seed {seed}, round {round}: decoy {:05} taken for an edition", e.playlist);
            }
        }
    }
}

#[test]
fn renumbering_playlists_never_changes_the_feature() {
    for seed in 1..=25i64 {
        let (mut s, film, mut feature) = property_disc(seed);
        s.decoys(&film, 120, 0, &["permute", "repeat", "subset", "dust"]);
        // A program that plays the feature by number, to be renumbered too.
        let with_program = seed % 2 == 0;
        if with_program {
            s.objs = vec![
                MovieObject { commands: vec![jump_title(1)], ..Default::default() },
                MovieObject { commands: vec![play(feature as u32)], ..Default::default() },
            ];
            s.titles = vec![hdmv(1)];
        }
        let mut rnd = Rnd::new(seed);
        for round in 0..4 {
            let old: Vec<i32> = s.playlists.keys().copied().collect();
            let perm = rnd.perm(5000);
            let mut renamed = std::collections::BTreeMap::new();
            let mut to = std::collections::BTreeMap::new();
            for (i, n) in old.iter().enumerate() {
                to.insert(*n, perm[i] as i32);
                renamed.insert(perm[i] as i32, s.playlists.remove(n).expect("a playlist"));
            }
            s.playlists = renamed;
            feature = to[&feature];
            if with_program {
                s.objs[1].commands[0] = play(feature as u32);
            }
            let r = s.open().analyze(&RankOptions::default());
            assert_eq!(
                r.main,
                Some(feature),
                "seed {seed}, round {round}: renumbering moved the main to {:05}, want {feature:05}\n{}",
                crate::tests::Pl(r.main),
                r.explain()
            );
        }
    }
}

fn open_and_rank(src: MemSource, feature: i32) {
    let d = open_source(Box::new(src)).expect("open");
    let r = d.analyze(&RankOptions::default());
    assert_eq!(r.main, Some(feature), "main {:05}, want {feature:05}", crate::tests::Pl(r.main));
}

/// A disc with thousands of playlists must open and rank quickly: small machines run this. The
/// time must grow with the number of playlists, not with its square. (The memory is held by
/// `tests/memory_budget.rs`, a binary of its own with a counting allocator.)
#[test]
fn large_disc_is_bounded() {
    let time_of = |n: usize| {
        let (s, feature) = big_disc(n);
        let mut best = std::time::Duration::MAX;
        for _ in 0..3 {
            let src = s.source();
            let t = Instant::now();
            open_and_rank(src, feature);
            best = best.min(t.elapsed());
        }
        best
    };
    let (t2, t8) = (time_of(2000), time_of(8000));
    eprintln!("2,000 playlists: opened and ranked in {t2:?}; 8,000 playlists: {t8:?}");
    // Debug builds are far slower than release ones, so only the growth is held tight.
    assert!(t2.as_secs() <= 30, "2,000 playlists took {t2:?}");
    // Four times the playlists: four times the work if linear, sixteen if every playlist were
    // compared with every other.
    assert!(
        t8 <= 10 * t2 + std::time::Duration::from_millis(300),
        "8,000 playlists took {t8:?} against {t2:?} for 2,000: that grows faster than the disc"
    );
}
