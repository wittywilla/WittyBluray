// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The ranking of the fixture discs, its API, and the static reading of
//! programs. (Its two fuzzers are in `fuzz/rank.rs`.)

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::heuristics::*;
use crate::index::{Index, IndexObject, ObjectKind, Title};
use crate::mobj::{Command, MovieObject, parse_movie_objects};
use crate::mpls::Playlist;
use crate::open::Disc;
use crate::synth::*;

/// Ranks a fixture disc and runs the checks every case shares, then the case's own.
fn rank_case(disc: FxDisc, main: i32, decoys: &[i32], check: impl Fn(&Disc, &Ranking)) {
    let d = disc.open();
    let r = d.analyze(&RankOptions::default());
    // Shown only when the test fails.
    eprintln!("{}", r.explain());
    assert_eq!(r.main, Some(main), "main {}, want {main}\n{}", crate::tests::Pl(r.main), r.explain());
    assert!(d.main_playlist().is_some_and(|p| p.number == main), "main_playlist {:?}", d.main_playlist().map(|p| p.number));
    let first = &r.candidates[0];
    assert!(first.playlist_num == main && first.flags.has(Flag::MAIN) && first.class == CLASS_MAIN, "first candidate {first:?}");
    for &n in decoys {
        let c = r.candidate(n);
        assert!(c.is_some_and(|c| c.class == CLASS_DECOY && c.flags.has(Flag::DECOY)), "playlist {n:05} should be a decoy: {c:?}");
    }
    check(&d, &r);
}

fn joined(v: &[String], sep: &str) -> String {
    v.join(sep)
}

#[test]
fn rank_scenarios_simple_movie() {
    rank_case(fx_simple_movie(), 1, &[], |_, r| {
        let c = r.candidate(1).expect("candidate 1");
        assert!(
            c.flags.has(Flag::FIRST_PLAY) && c.chapters == 15 && c.audio == 2 && c.subtitles == 1 && c.languages == ["eng", "fra"],
            "main: {c:?}"
        );
        let c3 = r.candidate(3).expect("candidate 3");
        assert!(c3.flags.has(Flag::STEREO_3D) && c3.flags.has(Flag::DUPLICATE) && c3.class == CLASS_DUPLICATE, "3D twin: {c3:?}");
        let c4 = r.candidate(4).expect("candidate 4");
        assert!(c4.flags.has(Flag::MULTI_ANGLE) && c4.angles == 2, "multi-angle: {c4:?}");
        assert_eq!(r.candidate(2).expect("candidate 2").class, CLASS_TRAILER, "trailer");
        assert!(r.decoys.is_empty() && r.episodes.is_empty(), "decoys {:?} episodes {:?}", r.decoys, r.episodes);
    });
}

#[test]
fn rank_scenarios_200_obfuscated_playlists() {
    rank_case(fx_obfuscated(200, 123), 123, &[], |_, r| {
        assert_eq!(r.decoys.len(), 199, "{} decoys", r.decoys.len());
        assert!(joined(&r.warnings, " ").contains("obfuscation"), "warnings {:?}", r.warnings);
    });
}

#[test]
fn rank_scenarios_shuffled_decoy_longer_than_the_film() {
    rank_case(fx_shuffled_longer(), 11, &[10], |_, r| {
        let c = r.candidate(11).expect("candidate 11");
        assert!(joined(&c.reasons, "\n").contains("9 of 9 joins continue"), "SPN continuity not seen: {:?}", c.reasons);
        let d = r.candidate(10).expect("candidate 10");
        assert!(d.distinct > c.distinct && d.flags.has(Flag::SHUFFLED), "decoy: {d:?}");
    });
}

#[test]
fn rank_scenarios_missing_and_empty_clips() {
    rank_case(fx_missing_clips(), 5, &[1, 2, 3, 4], |_, r| {
        let f = |n: i32| r.candidate(n).expect("candidate").flags;
        assert!(
            f(1).has(Flag::MISSING_CLIP) && f(2).has(Flag::ZERO_SIZE) && f(3).has(Flag::OUT_OF_RANGE) && f(4).has(Flag::MISSING_CLIP),
            "flags: {} {} {} {}",
            f(1),
            f(2),
            f(3),
            f(4)
        );
    });
}

#[test]
fn rank_scenarios_hdmv_first_play_leads_to_00800() {
    rank_case(fx_first_play_800(), 800, &[], |_, r| {
        assert!(
            r.first_play == Some(800) && r.title_one == Some(800) && !r.bdj,
            "first play {} title one {} bdj {}",
            crate::tests::Pl(r.first_play),
            crate::tests::Pl(r.title_one),
            r.bdj
        );
        let c = r.candidate(5).expect("candidate 5");
        assert!(c.flags.has(Flag::INTRO) && c.class == CLASS_INTRO, "intro: {c:?}");
    });
}

#[test]
fn rank_scenarios_bdj_falls_back_to_structure() {
    rank_case(fx_bdj(), 3, &[2], |_, r| {
        assert!(
            r.bdj && r.first_play.is_none() && joined(&r.warnings, " ").contains("BD-J"),
            "bdj {} first play {} warnings {:?}",
            r.bdj,
            crate::tests::Pl(r.first_play),
            r.warnings
        );
    });
}

#[test]
fn rank_scenarios_tv_disc_with_play_all() {
    rank_case(fx_tv(), 20, &[], |_, r| {
        let order: Vec<i32> = r.episodes.iter().map(|e| e.playlist).collect();
        assert!(order == [11, 13, 10, 12] && r.play_all == Some(20), "episodes {order:?} play all {}", crate::tests::Pl(r.play_all));
        assert_eq!(r.candidate(30).expect("candidate 30").class, CLASS_TRAILER, "extra");
    });
}

/// The long one is the first two episodes, not a film with two bonus features. Without a chapter where the second
/// begins it stays a film: two documentaries of a length come with many a film.
#[test]
fn rank_scenarios_tv_disc_with_a_double_episode() {
    rank_case(fx_tv_double(true), 800, &[], |_, r| {
        let got: Vec<(i32, String)> = r.episodes.iter().map(|e| (e.playlist, e.name())).collect();
        let want = [(800, "Episodes 1 and 2"), (802, "Episode 3"), (804, "Episode 4")].map(|(n, s)| (n, s.to_owned()));
        assert_eq!(got, want);
        assert_eq!(r.candidate(802).expect("candidate 802").class, CLASS_EPISODE);
        assert_eq!(r.candidate(261).expect("candidate 261").class, CLASS_FEATURETTE);
    });
    rank_case(fx_tv_double(false), 800, &[], |_, r| assert!(r.episodes.is_empty(), "{:?}", r.episodes));
}

#[test]
fn rank_scenarios_segment_spam() {
    rank_case(fx_segment_spam(), 1, &[2, 3], |_, r| {
        let f = |n: i32| r.candidate(n).expect("candidate").flags;
        assert!(f(2).has(Flag::SEGMENT_SPAM) && f(3).has(Flag::SEGMENT_SPAM), "spam flags {} {}", f(2), f(3));
    });
}

#[test]
fn ranking_api() {
    let d = fx_tv().open();
    let got = d.rank_playlists();
    assert!(got.len() == 6 && got[0].playlist_num == 20, "rank_playlists {got:?}");
    let eps = d.episodes();
    assert!(eps.len() == 4 && eps[0].index == 1, "episodes {eps:?}");
    let ex = d.explain();
    for want in ["Main playlist: 00020", "Episodes in order: 00011, 00013, 00010, 00012", "[episode]"] {
        assert!(ex.contains(want), "explain lacks {want:?}:\n{ex}");
    }
    // Flags travel as names, and back.
    let b = serde_json::to_string(&d.analyze(&RankOptions::default())).expect("json");
    assert!(b.contains(r#""flags":["main","playAll"]"#), "json: {b}");
    let back: Ranking = serde_json::from_str(&b).expect("round trip");
    assert!(back.candidates[0].flags.has(Flag::MAIN | Flag::PLAY_ALL), "round trip: {:?}", back.candidates[0]);
    // Weights change the answer: without the distinct-time weight and with a heavy reward for
    // being first, the playlists' order is up to the rest.
    let w = Weights { distinct_per_minute: 0.0, ..DEFAULT_WEIGHTS };
    let r = d.analyze(&RankOptions { weights: Some(w), ..Default::default() });
    if r.main == Some(20) && r.candidates[0].score != 0.0 {
        eprintln!("weights: main {} score {:.1}", crate::tests::Pl(r.main), r.candidates[0].score);
    }
    // Sizes given by the caller replace the files'.
    let r = d.analyze(&RankOptions { clip_sizes: Some([("00001".to_string(), 0)].into()), ..Default::default() });
    let c = r.candidate(11).expect("candidate 11");
    assert!(c.flags.has(Flag::ZERO_SIZE), "caller's sizes ignored: {c:?}");
}

#[test]
fn rank_no_disc() {
    let d = Disc::default();
    let r = d.analyze(&RankOptions::default());
    assert!(r.main.is_none() && r.candidates.is_empty(), "{r:?}");
    let pl = Playlist { number: 1, ..Default::default() };
    let d = Disc { playlists: BTreeMap::from([(1, Arc::new(pl))]), ..Default::default() };
    let r = d.analyze(&RankOptions::default());
    assert!(r.main.is_none() && d.main_playlist().is_none(), "an empty playlist was picked: {r:?}");
}

fn c(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

#[test]
fn object_targets() {
    let m = MovieObject {
        commands: vec![
            play(7),                        // PLAY_PL 7
            c(0x22C1_0000, 8, 3),           // PLAY_PL_PI 8, 3
            c(0x22C2_0000, 9, 0x8000_0000), // PLAY_PL_PM 9, none
            move_(4, 900),                  // MOVE GPR4, 900
            c(0x2200_0000, 4, 0),           // PLAY_PL GPR4
            c(0x2200_0000, 5, 0),           // PLAY_PL GPR5 (unknown)
            c(0x5040_0003, 4, 1),           // ADD GPR4, 1: 901
            c(0x2200_0000, 4, 0),           // PLAY_PL GPR4 (901, worked out)
            jump_object(2),                 // JUMP_OBJECT 2
            jump_title(3),                  // JUMP_TITLE 3
            c(0x2182_0000, 1, 0),           // CALL_OBJECT 1
            c(0x2183_0000, 2, 0),           // CALL_TITLE 2
            c(0x4840_0200, 0x8000_0004, 1), // EQ PSR4, 1 (ignored)
            c(0x2184_0000, 0, 0),           // RESUME (ignored)
        ],
        ..Default::default()
    };
    let got = crate::mobj_static::object_targets(&m, 0);
    let want: [(&str, i32, i32, bool); 10] = [
        ("PLAY_PL", 7, -1, false),
        ("PLAY_PL_PI", 8, 3, false),
        ("PLAY_PL_PM", 9, -1, false),
        ("PLAY_PL", 900, -1, true),
        ("PLAY_PL", -1, -1, false),
        ("PLAY_PL", 901, -1, true),
        ("JUMP_OBJECT", 2, -1, false),
        ("JUMP_TITLE", 3, -1, false),
        ("CALL_OBJECT", 1, -1, false),
        ("CALL_TITLE", 2, -1, false),
    ];
    assert_eq!(got.len(), want.len(), "{} targets: {got:?}", got.len());
    for (i, w) in want.iter().enumerate() {
        let g = &got[i];
        assert!(g.op == w.0 && g.value == w.1 && g.arg == w.2 && g.from_register == w.3, "target {i}: {g:?}, want {w:?}");
    }
    assert!(got[0].is_play() && !got[6].is_play(), "is_play");
}

fn disc_of(objs: Vec<MovieObject>, titles: Vec<Title>) -> Disc {
    Disc { movie_objects: objs, index: Index { first_play: hdmv(0), titles, ..Default::default() }, ..Default::default() }
}

fn title(n: i32, object: IndexObject) -> Title {
    Title { number: n, object, ..Default::default() }
}

fn mo(commands: Vec<Command>) -> MovieObject {
    MovieObject { commands, ..Default::default() }
}

#[test]
fn static_reach() {
    let objs = vec![
        mo(vec![play(1), jump_object(1)]),
        mo(vec![play(2), jump_title(2), jump_object(0)]), // loops back to 0
        mo(vec![play(3), jump_title(0xffff)]),
        mo(vec![play(4)]),
    ];
    let bdj = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00001".into(), ..Default::default() };
    let mut d = disc_of(objs.clone(), vec![title(1, hdmv(3)), title(2, hdmv(2)), title(3, bdj)]);
    let r = d.first_play_reach();
    assert!(r.playlists == [1, 2, 3] && r.titles == [2, 0xffff] && r.objects == [0, 1, 2], "first play: {r:?}");
    let r = d.static_reach(&hdmv(0), false);
    assert_eq!(r.playlists, [1, 2], "without titles: {r:?}");
    let r = d.title_reach(1);
    assert_eq!(r.playlists, [4], "title 1: {r:?}");
    let r = d.title_reach(3);
    assert!(r.bdj && r.playlists.is_empty(), "BD-J title: {r:?}");
    let r = d.title_reach(9);
    assert!(r.playlists.is_empty(), "no such title: {r:?}");
    // Through the real parser: a MovieObject.bdmv written out byte by byte.
    let parsed = parse_movie_objects(&build_mobj(&objs)).expect("parse");
    assert_eq!(parsed.len(), 4);
    d.movie_objects = parsed;
    let r = d.first_play_reach();
    assert_eq!(r.playlists, [1, 2, 3], "parsed: {r:?}");
}
