// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The fuzzers of the ranking, the static reading of programs and the class-file reader (Go
//! heuristics_test.go `FuzzRankPlaylists` and `FuzzMovieObject`, fuzz_test.go
//! `FuzzClassConstants`).

use std::sync::Arc;

use crate::bdjstatic::{class_constants, playlist_numbers_in};
use crate::clpi::parse_clip;
use crate::heuristics::RankOptions;
use crate::index::{Index, Title};
use crate::mobj::{Command, MovieObject, parse_movie_objects};
use crate::mobj_static::{MAX_ABS_VALUES, MAX_REACH_OBJECTS, object_targets};
use crate::mpls::parse_playlist;
use crate::open::Disc;
use crate::synth::*;

const N: usize = 2000;

/// The ranking reads whatever a disc's playlists say, so no playlist may crash it or make it
/// pick something unreadable. An input is `[seed][a's length, two bytes][a][b]`: Go's fuzzer
/// took the three as separate arguments.
#[test]
fn fuzz_rank_playlists() {
    let pack = |a: &[u8], b: &[u8], seed: u8| cat(&[&[seed], &be16(a.len()), a, b]);
    let one = fx_mpls(&FxPlaylist { items: vec![whole("00001", 10.0, &[])], ..Default::default() });
    let two = fx_mpls(&FxPlaylist { items: vec![whole("00002", 1.0, &[]), whole("00001", 10.0, &[])], ..Default::default() });
    let mut seeds = vec![pack(&one, &two, 3), pack(b"MPLS0200", &[], 0)];
    seeds.extend(fuzz_seeds(&seeds[0].clone()));
    fuzz_run(&seeds, N, |p| {
        if p.len() < 3 {
            return;
        }
        let seed = p[0];
        let at = (3 + usize::from(u16::from_be_bytes([p[1], p[2]]))).min(p.len());
        let (a, b) = (&p[3..at], &p[at..]);
        let mut d = Disc {
            index: Index {
                first_play: hdmv(0),
                titles: vec![Title { number: 1, object: hdmv(0), ..Default::default() }],
                ..Default::default()
            },
            ..Default::default()
        };
        for (i, raw) in [a, b].into_iter().enumerate() {
            if let Ok(pl) = parse_playlist(i as i32, raw) {
                d.playlists.insert(i as i32, Arc::new(pl));
            }
        }
        if seed & 1 != 0
            && let Ok(cb) = parse_clip("00001", &fx_clip(32, SEC, SEC + u32::from(seed) * SEC, i32::from(seed >> 4)))
        {
            d.clips.insert("00001".into(), Arc::new(cb));
        }
        let mut cmds = Vec::new();
        let mut i = 0;
        while i + 12 <= b.len() && cmds.len() < 32 {
            let w = |k: usize| u32::from_be_bytes([b[i + k], b[i + k + 1], b[i + k + 2], b[i + k + 3]]);
            cmds.push(Command { op: w(0), dst: w(4), src: w(8) });
            i += 12;
        }
        d.movie_objects = vec![MovieObject { commands: cmds, ..Default::default() }];
        let opts = RankOptions { clip_sizes: Some([("00001".to_string(), i64::from(seed) - 1)].into()), ..Default::default() };
        let r = d.analyze(&opts);
        let _ = r.explain();
        if r.main >= 0 {
            assert!(d.playlists.contains_key(&r.main), "picked playlist {} that isn't there", r.main);
            let c = r.candidate(r.main).expect("the main candidate");
            assert!(c.distinct > 0.0, "picked an unreadable playlist: {c:?}");
        }
    });
}

/// A static reading of any program must come back and stay bounded.
#[test]
fn fuzz_movie_object() {
    let seed = build_mobj(&[MovieObject {
        commands: vec![play(1), jump_object(0), move_(1, 5), Command { op: 0x2200_0000, dst: 1, src: 0 }],
        ..Default::default()
    }]);
    let mut seeds = fuzz_seeds(&seed);
    seeds.push(b"MOBJ0200".to_vec());
    fuzz_run(&seeds, N, |b| {
        let Ok(objs) = parse_movie_objects(b) else { return };
        for (i, o) in objs.iter().enumerate().take(32) {
            // A register may hold up to MAX_ABS_VALUES constants, each a target.
            let ts = object_targets(o, i);
            assert!(ts.len() <= MAX_ABS_VALUES * o.commands.len(), "{} targets from {} commands", ts.len(), o.commands.len());
        }
        let d = Disc {
            movie_objects: objs,
            index: Index {
                first_play: hdmv(0),
                titles: vec![
                    Title { number: 1, object: hdmv(0), ..Default::default() },
                    Title { number: 2, object: hdmv(1), ..Default::default() },
                ],
                ..Default::default()
            },
            ..Default::default()
        };
        let r = d.first_play_reach();
        assert!(r.objects.len() <= MAX_REACH_OBJECTS, "visited {} objects", r.objects.len());
        let _ = d.title_reach(2);
    });
}

#[test]
fn fuzz_class_constants() {
    let mut seeds = fuzz_seeds(&syn_class(&["bd://0.PLAYLIST:00800", "00801"], &[5, 1000, 70000]));
    seeds.push(vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 3, 5, 0, 0, 0, 0, 0, 0, 0, 0]);
    fuzz_run(&seeds, N, |b| {
        let (strs, ints) = class_constants(b);
        let mut total = 0;
        for s in &strs {
            total += s.len();
            playlist_numbers_in(s);
        }
        assert!(total <= b.len() && ints.len() <= b.len(), "{total} bytes of strings and {} numbers from {} bytes", ints.len(), b.len());
    });
}
