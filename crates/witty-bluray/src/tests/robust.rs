// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Damage, truncation and hostile input: what a 1:1 copy that went wrong, or a file made to break
//! a parser, must not be able to do.

use crate::bdjstatic::{class_constants, playlist_numbers_in};
use crate::clpi::{MAX_EP_ENTRIES_PER_CLIP, parse_clip};
use crate::heuristics::{Flag, RankOptions};
use crate::index::{Index, IndexObject, ObjectKind, Title, parse_index};
use crate::mobj::{Command, MovieObject, parse_movie_objects};
use crate::mobj_static::{MAX_ABS_WORK, ReachStart, object_targets};
use crate::mpls::{Mark, PlayItem, Playlist, parse_playlist};
use crate::nav::{Nav, NavOptions};
use crate::open::Disc;
use crate::synth::*;
use crate::{bdjo::parse_bdj_object, meta::parse_disc_meta, open::open};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn chapters_across_play_items() {
    let sec = SEC;
    let pl = Playlist {
        items: vec![
            PlayItem { clip: "00001".into(), in_: 10 * sec, out: 110 * sec, ..Default::default() }, // 100 s
            PlayItem { clip: "00002".into(), in_: 500 * sec, out: 560 * sec, ..Default::default() }, // 60 s, starts at 100
            PlayItem { clip: "00003".into(), in_: 20 * sec, out: 60 * sec, ..Default::default() },  // 40 s, starts at 160
        ],
        marks: vec![
            Mark { type_: 1, item: 0, time: 10 * sec, ..Default::default() },  // 0
            Mark { type_: 2, item: 0, time: 50 * sec, ..Default::default() },  // a link point: not a chapter
            Mark { type_: 1, item: 1, time: 530 * sec, ..Default::default() }, // 130
            Mark { type_: 1, item: 0, time: 60 * sec, ..Default::default() },  // 50, out of order in the file
            Mark { type_: 1, item: 2, time: 5 * sec, ..Default::default() },   // before its item: moved to 160
            Mark { type_: 1, item: 7, time: 0, ..Default::default() },         // no such item: left out
            Mark { type_: 1, item: 1, time: 530 * sec, ..Default::default() }, // the same instant again
            Mark { type_: 1, item: 2, time: 900 * sec, ..Default::default() }, // past its item's end: would start at the very end
        ],
        ..Default::default()
    };
    let got = pl.chapters().expect("chapters");
    // start, duration, item, mark, adjusted
    let want = [(0.0, 50.0, 0, 0, false), (50.0, 80.0, 0, 3, false), (130.0, 30.0, 1, 2, false), (160.0, 40.0, 2, 4, true)];
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (i, w) in want.iter().enumerate() {
        let g = &got[i];
        assert!(
            g.number == i as i32 + 1
                && (g.start - w.0).abs() <= 1e-9
                && (g.duration - w.1).abs() <= 1e-9
                && g.item == w.2
                && g.mark == w.3
                && g.adjusted == w.4,
            "chapter {}: {g:?}, want {w:?}",
            i + 1
        );
    }
    assert!(Playlist::default().chapters().is_none(), "a playlist with nothing has no chapters");
    assert_eq!(pl.chapter_faults(), (1, 2), "faults: with no item, outside");
}

fn read(dir: &std::path::Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join("BDMV").join(rel)).expect("a file")
}

fn write(dir: &std::path::Path, rel: &str, b: &[u8]) {
    std::fs::write(dir.join("BDMV").join(rel), b).expect("a file");
}

fn find(hay: &[u8], needle: &str) -> usize {
    hay.windows(needle.len()).position(|w| w == needle.as_bytes()).expect("the name is in the file")
}

#[test]
fn backup_fallback_and_repair() {
    let (s, film) = small_disc(21);
    let tmp = s.write_folder();
    let dir = tmp.path();
    let good = read(dir, "PLAYLIST/00800.mpls");

    // index.bdmv cut short: the BACKUP copy is read.
    let ix = read(dir, "index.bdmv");
    write(dir, "index.bdmv", &ix[..50]);
    // A clip information file that is not one at all.
    write(dir, &format!("CLIPINF/{}.clpi", film[0]), b"junk");
    // The feature's playlist damaged in a way that still parses: its second play item names a
    // clip the disc does not have.
    let mut bad = good.clone();
    let at = find(&bad, &format!("{}M2TS", film[1]));
    bad[at..at + 5].copy_from_slice(b"99998");
    write(dir, "PLAYLIST/00800.mpls", &bad);
    // A playlist only the backup still has.
    std::fs::remove_file(dir.join("BDMV/PLAYLIST/00900.mpls")).expect("removed");

    let d = open(dir).expect("opens");
    for want in ["index.bdmv".to_string(), format!("CLIPINF/{}.clpi", film[0]), "PLAYLIST/00800.mpls".into(), "PLAYLIST/00900.mpls".into()]
    {
        assert!(d.from_backup.contains(&want), "{want} was not taken from BACKUP: {:?}", d.from_backup);
    }
    assert!(d.damaged.is_empty(), "damaged: {:?}", d.damaged);
    assert!(same_clips(d.playlists.get(&800).map(|p| &**p), &film), "playlist 800 was not repaired");
    assert!(d.notes.join("\n").contains("Playlist 00800 contradicts"), "notes: {:?}", d.notes);
    let r = d.analyze(&RankOptions::default());
    assert!(
        r.main == Some(800) && r.first_play == Some(800),
        "main {}, first play {}",
        crate::tests::Pl(r.main),
        crate::tests::Pl(r.first_play)
    );

    // Both copies of a playlist damaged the same way: it stays, flagged.
    write(dir, "BACKUP/PLAYLIST/00800.mpls", &bad);
    let d2 = open(dir).expect("opens");
    let r = d2.analyze(&RankOptions::default());
    let c = r.candidate(800);
    assert!(c.is_some_and(|c| c.flags.has(Flag::MISSING_CLIP)), "playlist 800 with a missing clip: {c:?}");
    assert!(
        d2.consistency().iter().any(|x| x.kind == "clipMissing" && x.playlist == 800 && x.severity == "error"),
        "consistency does not name the missing clip: {:?}",
        d2.consistency()
    );
}

#[test]
fn mismatched_index_and_movie_objects() {
    let (s, _) = small_disc(22);
    let tmp = s.write_folder();
    let dir = tmp.path();
    // The first copy of MovieObject.bdmv is an older, shorter one: the index names an object it
    // does not have. The backups agree.
    write(dir, "MovieObject.bdmv", &build_mobj(&[MovieObject { commands: vec![jump_title(1)], ..Default::default() }]));
    let d = open(dir).expect("opens");
    assert!(
        d.movie_objects.len() == 2 && d.from_backup.contains(&"MovieObject.bdmv".to_string()),
        "{} movie objects, from backup {:?}, notes {:?}",
        d.movie_objects.len(),
        d.from_backup,
        d.notes
    );
    let r = d.analyze(&RankOptions::default());
    assert_eq!(r.first_play, Some(800), "first play {}", crate::tests::Pl(r.first_play));
    // A backup that merely differs from a good first copy is only remarked on.
    let (s2, _) = small_disc(23);
    let tmp2 = s2.write_folder();
    write(tmp2.path(), "BACKUP/MovieObject.bdmv", &build_mobj(&[MovieObject::default(), MovieObject::default()]));
    let d2 = open(tmp2.path()).expect("opens");
    assert!(
        d2.from_backup.is_empty() && d2.notes.join("\n").contains("MovieObject.bdmv and its BACKUP copy differ"),
        "from backup {:?}, notes {:?}",
        d2.from_backup,
        d2.notes
    );
}

#[test]
fn movie_only_folders() {
    let (mut s, film) = small_disc(24);
    s.no_program = true;
    let tmp = s.write_folder();
    let dir = tmp.path();
    std::fs::remove_dir_all(dir.join("BDMV/BACKUP")).expect("removed");
    for p in [dir.to_path_buf(), dir.join("BDMV")] {
        let d = open(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(
            d.movie_only && d.damaged.is_empty() && !d.encrypted,
            "movie only {}, damaged {:?}, encrypted {}",
            d.movie_only,
            d.damaged,
            d.encrypted
        );
        assert!(same_clips(d.main_playlist().map(|p| &**p), &film), "main playlist: {:?}", d.main_playlist());
        // A movie-only copy must start (`start` always answers; it must not panic or hang).
        let _ = Nav::new(Arc::new(d), NavOptions::default()).start();
    }
    // Playlists gone too: each clip plays by itself.
    std::fs::remove_dir_all(dir.join("BDMV/PLAYLIST")).expect("removed");
    let d = open(dir).expect("opens");
    assert_eq!(d.playlists.len(), s.clips.len(), "playlists made from clips");
}

/// No prefix of any structure file, and no file with bytes changed, may panic a parser or make it
/// run long.
#[test]
fn truncated_and_corrupt_structures() {
    let mut s = new_syn(25);
    let film = s.film(8, 300.0, Evidence { carry: true, ..Default::default() });
    let af = film[0].clone();
    let p = s.feature(1, &film);
    p.ss = true;
    p.items[3].angles = vec![af];
    p.items[2].ig = true;
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), syn_bdjo("00000", &[1, 2]));
    let files = s.structures();
    let parse = |name: &str, b: &[u8]| {
        if name.ends_with("index.bdmv") {
            let _ = parse_index(b);
        } else if name.ends_with("MovieObject.bdmv") {
            let _ = parse_movie_objects(b);
        } else if name.ends_with(".mpls") {
            if let Ok(pl) = parse_playlist(1, b) {
                let _ = pl.chapters();
            }
        } else if name.ends_with(".clpi") {
            if let Ok(c) = parse_clip("00001", b) {
                c.entry_at(0x1011, 0, 123456);
                c.playable_seconds(1 << 20);
            }
        } else if name.ends_with(".bdjo") {
            let _ = parse_bdj_object("00000", b);
        }
    };
    let mut rnd = Rnd::new(1);
    let start = Instant::now();
    for (name, b) in &files {
        if name.contains("BACKUP") {
            continue;
        }
        for n in 0..=b.len() {
            parse(name, &b[..n]);
        }
        for _ in 0..3000 {
            let mut c = b.clone();
            for _ in 0..1 + rnd.intn(4) {
                let k = rnd.intn(c.len());
                c[k] = rnd.intn(256) as u8;
            }
            parse(name, &c);
        }
        let mut i = 8;
        while i + 4 <= b.len() && i < 400 {
            // every early field at its extremes
            for v in [0xffff_ffffu32, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0] {
                let mut c = b.clone();
                c[i..i + 4].copy_from_slice(&v.to_be_bytes());
                parse(name, &c);
            }
            i += 1;
        }
    }
    assert!(start.elapsed() < Duration::from_secs(20), "parsing damaged files took {:?}", start.elapsed());
}

/// A playlist cut off inside its chapter marks keeps its play items.
#[test]
fn damaged_parts_are_left_out() {
    let mut s = new_syn(26);
    let film = s.film(4, 600.0, Evidence { carry: true, ..Default::default() });
    s.feature(1, &film);
    let b = s.mpls(&s.playlists[&1]);
    let pl = parse_playlist(1, &b[..b.len() - 5]).expect("parses");
    assert!(
        pl.items.len() == 4 && !pl.warnings.is_empty() && !pl.marks.is_empty(),
        "{} items, {} marks, warnings {:?}",
        pl.items.len(),
        pl.marks.len(),
        pl.warnings
    );
    // A stream table that claims more streams than it holds: the streams before the damage stay,
    // and the next play item is untouched.
    let mut c = b.clone();
    let stn = find(&c, &format!("{}M2TS", film[0])) + 32;
    c[stn + 5] = 200; // audio streams
    let pl = parse_playlist(1, &c).expect("parses");
    assert!(
        pl.items.len() == 4 && pl.items[0].video.len() == 1 && pl.items[1].audio.len() == 2 && !pl.warnings.is_empty(),
        "items {}, video {}, next item's audio {}, warnings {:?}",
        pl.items.len(),
        pl.items[0].video.len(),
        pl.items[1].audio.len(),
        pl.warnings
    );
    // Clip information with its entry-point map cut off.
    let cl = &s.clips[&film[0]];
    let mut cb = s.clpi(cl);
    let clip = parse_clip(&film[0], &cb[..cb.len() - 40]).expect("parses");
    assert!(
        clip.duration() != 0.0 && clip.programs.len() == 1 && clip.ep_maps.len() == 1,
        "duration {}, programs {}, maps {}, warnings {:?}",
        clip.duration(),
        clip.programs.len(),
        clip.ep_maps.len(),
        clip.warnings
    );
    cb[12..16].copy_from_slice(&0xffff_fff0u32.to_be_bytes()); // the program table's address is nonsense
    let clip = parse_clip(&film[0], &cb).expect("parses");
    assert!(!clip.warnings.is_empty() && clip.duration() != 0.0 && clip.ep_maps.len() == 1, "clip {clip:?}");
}

#[test]
fn stream_tables_are_shared() {
    let mut s = new_syn(27);
    let film = s.film(20, 100.0, Evidence { carry: true, ..Default::default() });
    s.feature(1, &film);
    s.decoys(&film, 50, 2, &["permute"]);
    let d = s.open();
    let a = &d.playlists[&1].items;
    let b = &d.playlists[&30].items;
    assert!(
        Arc::ptr_eq(&a[0].audio, &a[19].audio) && Arc::ptr_eq(&a[0].audio, &b[5].audio),
        "play items with the same stream table do not share it"
    );
    assert!(d.stn.streams <= 20, "{} streams kept for one stream table", d.stn.streams);
}

/// The entry-point map splits a time across a coarse and a fine entry that overlap in one bit;
/// every entry must come back within a fine step (5.7 ms) of the time it was written with, and
/// packet numbers past 2^17 exactly.
#[test]
fn entry_point_map_times() {
    let mut s = new_syn(28);
    let c = s.add_clip("00001", 3 * SEC, 3.0 * 3600.0);
    c.ep_sec = 1;
    c.packets = 9 << 20;
    let c = c.clone();
    let clip = parse_clip("00001", &s.clpi(&c)).expect("parses");
    assert!(clip.ep_maps.len() == 1 && clip.warnings.is_empty(), "{:?}", clip.warnings);
    let es = &clip.ep_maps[0].entries;
    assert_eq!(es.len(), 3 * 3600);
    for (k, e) in es.iter().enumerate() {
        let want_pts = (3 * u64::from(SEC) + k as u64 * u64::from(SEC)) as u32;
        let want_spn = (k as u64 * u64::from(SEC)) * u64::from(c.packets) / u64::from(c.end - c.start);
        let d = i64::from(want_pts) - i64::from(e.pts);
        assert!(
            (0..=256).contains(&d) && u64::from(e.spn) == want_spn,
            "entry {k}: time {} (want {want_pts}), packet {} (want {want_spn})",
            e.pts,
            e.spn
        );
    }
    let e = clip.entry_at(0x1011, 0, 3 * SEC + 7000 * SEC + SEC / 2).expect("an entry");
    assert_eq!((e.pts + 300) / SEC, 7003, "entry at 7000.5 s: {e:?}");
}

/// A map whose coarse entries point back and forth would, read naively, give 65,535 x 262,143
/// entries from a file of a megabyte.
#[test]
fn hostile_entry_point_map() {
    const N_COARSE: u64 = 65535;
    const N_FINE: u64 = 262143;
    let mut b = vec![0u8; 60];
    b[..8].copy_from_slice(b"HDMV0200");
    b[8..12].copy_from_slice(&60u32.to_be_bytes());
    let seq = cat(&[&be32(0), &[0, 1], &be32(0), &[1, 0], &be16(0x1001), &be32(0), &be32(0), &be32(90000)]);
    b.extend(seq);
    let l = b.len() as u32;
    b[12..16].copy_from_slice(&l.to_be_bytes());
    b.extend([0u8; 6]);
    let l = b.len() as u32;
    b[16..20].copy_from_slice(&l.to_be_bytes());
    let v = 1u64 << 34 | N_COARSE << 18 | N_FINE;
    let mut coarse = Vec::new();
    for k in 0..N_COARSE {
        let r = if k % 2 == 1 { N_FINE as u32 } else { 0 };
        coarse.extend(cat(&[&be32(r << 14), &be32(0)]));
    }
    let body = cat(&[
        &[0, 1],
        &be16(0x1011),
        &be16((v >> 32) as usize),
        &be32(v as u32),
        &be32(14),
        &be32((4 + coarse.len()) as u32),
        &coarse,
        &vec![0u8; N_FINE as usize * 4],
    ]);
    let b = cat(&[&b, &be32((body.len() + 2) as u32), &be16(1), &body]);
    let start = Instant::now();
    let clip = parse_clip("00001", &b).expect("parses");
    let n: usize = clip.ep_maps.iter().map(|m| m.entries.len()).sum();
    assert!(n <= MAX_EP_ENTRIES_PER_CLIP && start.elapsed() <= Duration::from_secs(2), "{n} entries in {:?}", start.elapsed());
}

/// Counts are the file's word: 10,000 objects of 100,000 commands each in a file of a few bytes
/// must not make room for 12 GB of commands: the parse must fail quickly and cheaply.
#[test]
fn movie_object_counts_are_not_trusted() {
    let mut b = vec![0u8; 40];
    b[..8].copy_from_slice(b"MOBJ0200");
    b.extend([0u8; 8]);
    b.extend(be16(10000));
    for _ in 0..40 {
        b.extend(cat(&[&be16(0), &be16(65535)]));
    }
    let start = Instant::now();
    assert!(parse_movie_objects(&b).is_err(), "a cut-off file parsed");
    assert!(start.elapsed() < Duration::from_secs(1));
}

fn cmd(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

fn mo(commands: Vec<Command>) -> MovieObject {
    MovieObject { commands, ..Default::default() }
}

#[test]
fn abstract_reading_of_programs() {
    let eq = |gpr, v| cmd(0x4840_0200, gpr, v); // EQ GPRn, v
    let goto_pc = |pc| cmd(0x2081_0000, pc, 0); // GOTO pc
    let play_reg = |gpr| cmd(0x2200_0000, gpr, 0); // PLAY_PL GPRn
    let add = |gpr, v| cmd(0x5040_0003, gpr, v); // ADD GPRn, v
    let mul = |gpr, v| cmd(0x5040_0005, gpr, v); // MUL GPRn, v
    let call_obj = |n| cmd(0x2182_0000, n, 0); // CALL_OBJECT n
    let rnd = |gpr, v| cmd(0x5040_0008, gpr, v); // RND GPRn, v
    let move_reg = |dst, src| cmd(0x5000_0001, dst, src);
    let disc = |objs: Vec<MovieObject>| Disc {
        movie_objects: objs,
        index: Index {
            first_play: hdmv(0),
            titles: vec![Title { number: 1, object: hdmv(1), ..Default::default() }],
            ..Default::default()
        },
        ..Default::default()
    };

    // A register computed in first play chooses among a hundred playlists in title 1; only the
    // one it selects is reached.
    let mut table = Vec::new();
    for n in 0..100 {
        table.push(eq(9, n));
        table.push(play(n));
    }
    let d = disc(vec![mo(vec![move_(9, 6), mul(9, 7), add(9, 1), jump_title(1)]), mo(table)]);
    let r = d.first_play_reach();
    assert!(r.playlists == [43] && r.certain == [43] && r.unknown == 0 && !r.incomplete, "computed register: {:?}", r.playlists);
    // The same title entered with unknown registers could play any of them.
    let r = d.title_reach(1);
    assert!(r.playlists.len() == 100 && r.certain.is_empty(), "unknown register: {} playlists, certain {:?}", r.playlists.len(), r.certain);

    // "Have I been here before": on a disc just put in the registers are zero, so the first-run
    // branch is the one taken.
    let d = disc(vec![mo(vec![
        eq(1, 1),
        goto_pc(5), // if GPR1 == 1 goto 5
        move_(1, 1),
        play(10),
        goto_pc(6),
        play(20),
        play(30),
    ])]);
    assert_eq!(d.first_play_reach().playlists, [10, 30], "first run");
    assert_eq!(d.static_reach(&hdmv(0), false).playlists, [10, 20, 30], "any run");

    // A register that may hold several values gives one target each; one drawn at random from a
    // hundred gives none, counted as unknown.
    let d = disc(vec![mo(vec![rnd(2, 3), add(2, 800), play_reg(2), rnd(3, 100), play_reg(3), play_reg(0x8000_0004)])]);
    let r = d.first_play_reach();
    assert!(
        r.playlists == [801, 802, 803] && r.unknown == 2 && r.certain.is_empty(),
        "sets of values: {:?}, unknown {}, certain {:?}",
        r.playlists,
        r.unknown,
        r.certain
    );
    let ts = object_targets(&d.movie_objects[0], 0);
    assert!(ts.len() == 5 && ts[0].alternatives == 3 && ts[0].from_register, "targets: {ts:?}");

    // Registers travel into called objects and back out as unknown.
    let d = disc(vec![mo(vec![move_(5, 77), call_obj(1), play_reg(5)]), mo(vec![move_reg(6, 5), play_reg(6)])]);
    let r = d.first_play_reach();
    assert!(r.playlists == [77] && r.objects == [0, 1], "through a call: {r:?}");

    // After a playlist with a menu the registers may be anything, so both ways of a comparison
    // are followed; after one without, they are known.
    let menu = Playlist {
        number: 1,
        items: vec![PlayItem {
            clip: "00001".into(),
            ig: Arc::from(vec![crate::mpls::Stream { kind: "ig", ..Default::default() }]),
            ..Default::default()
        }],
        ..Default::default()
    };
    let logo = Playlist { number: 2, items: vec![PlayItem { clip: "00002".into(), ..Default::default() }], ..Default::default() };
    let prog = |first| mo(vec![move_(4, 1), play(first), eq(4, 1), goto_pc(5), play(50), play(60)]);
    let mut d = disc(vec![prog(1)]);
    d.playlists = [(1, Arc::new(menu)), (2, Arc::new(logo))].into();
    assert_eq!(d.first_play_reach().playlists, [1, 50, 60], "after a menu");
    d.movie_objects[0] = prog(2);
    assert_eq!(d.first_play_reach().playlists, [2, 60], "after a logo");

    // Loops end: a counter that never stops, a jump to itself, objects that call each other, and
    // a program far past the budget.
    let d = disc(vec![
        mo(vec![add(1, 1), play(5), goto_pc(0)]),
        mo(vec![goto_pc(0)]),
        mo(vec![cmd(0x2180_0000, 3, 0)]),
        mo(vec![cmd(0x2180_0000, 2, 0)]),
    ]);
    for o in 0..3 {
        let r = d.static_reach(&hdmv(o), true);
        assert!(o != 0 || r.playlists == [5], "loop: {r:?}");
    }
    // A long program is read to its end: 124,000 commands that write every register and compare
    // them all.
    let mut long = Vec::new();
    for i in 0..4096 {
        long.push(move_(i, i));
    }
    for i in 0..60000u32 {
        long.push(add(i % 4096, 1));
        long.push(eq(i % 4096, 7));
    }
    long.push(move_(0, 0));
    long.push(play(9));
    let d = disc(vec![mo(long)]);
    let mut budget = MAX_ABS_WORK;
    let r = d.static_reach_within(&d.index.first_play, true, ReachStart::Zero, &mut budget);
    assert!(!r.incomplete && r.playlists == [9], "a long program: incomplete {}, playlists {:?}", r.incomplete, r.playlists);
    // Read once, command by command: no command is read twice and no state merged past a few pages.
    let spent = MAX_ABS_WORK - budget;
    assert!(spent <= 124_100 + 16 * 64, "a long program cost {spent} units of work");
    // A loop in which every register keeps taking new values reaches its fixed point (each register
    // "anything" after a few rounds) well within the budget: only the loop's start merges states. It never
    // leaves, so the PLAY_PL after it is never reached.
    let mut lp: Vec<Command> = (0..4096).map(|i| add(i, 1)).collect();
    lp.push(goto_pc(0));
    lp.push(play(9));
    let d = disc(vec![mo(lp)]);
    let mut budget = MAX_ABS_WORK;
    let r = d.static_reach_within(&d.index.first_play, true, ReachStart::Zero, &mut budget);
    assert!(!r.incomplete && r.playlists.is_empty(), "a register loop: incomplete {}, playlists {:?}", r.incomplete, r.playlists);
    let spent = MAX_ABS_WORK - budget;
    assert!(spent < MAX_ABS_WORK / 4, "a register loop cost {spent} units of work");
    // Given less than that, the reading stops at the budget and says so.
    let mut budget = spent / 2;
    assert!(
        d.static_reach_within(&d.index.first_play, true, ReachStart::Zero, &mut budget).incomplete,
        "a program past the budget was read to the end"
    );
    assert!(budget <= 0, "the budget was spent: {budget} left");
}

/// A disc whose movie objects jump to one another in a long chain can't make the static reading nest
/// as deep as the chain: past `MAX_REACH_DEPTH` the reach stops, says it is incomplete, and the stack is
/// never at risk (the walk runs here on a thread with a small stack that the whole chain would overflow).
#[test]
fn a_long_chain_of_movie_objects_does_not_nest_without_end() {
    let call_obj = |n| cmd(0x2182_0000, n, 0); // CALL_OBJECT n
    let chain = |len: u32| Disc {
        movie_objects: (0..len).map(|i| if i + 1 < len { mo(vec![call_obj(i + 1)]) } else { mo(vec![play(7)]) }).collect(),
        index: Index { first_play: hdmv(0), ..Default::default() },
        ..Default::default()
    };
    let short = chain(10);
    let r = short.static_reach(&short.index.first_play, false);
    assert!(!r.incomplete && r.playlists == [7], "a chain of ten is read to its end: {r:?}");
    let long = chain(5000);
    let r = std::thread::Builder::new()
        .stack_size(512 << 10)
        .spawn(move || long.static_reach(&long.index.first_play, false))
        .unwrap()
        .join()
        .expect("no overflow");
    assert!(r.incomplete && r.playlists.is_empty(), "{:?}", (r.incomplete, &r.playlists));
    assert_eq!(r.objects.len(), crate::mobj_static::MAX_REACH_DEPTH);
}

#[test]
fn class_constants_and_bdj_hints() {
    let class = syn_class(&["bd://0.PLAYLIST:00800", "00801", "see 00802.mpls", "12 and 99999 monkeys"], &[5, 1000, 40000, -3]);
    let (strs, ints) = class_constants(&class);
    assert!(strs.len() == 4 && ints == [5, 1000, 40000, -3], "strings {strs:?}, numbers {ints:?}");
    for n in 0..class.len() {
        class_constants(&class[..n]);
    }
    let (s, i) = class_constants(b"not a class");
    assert!(s.is_empty() && i.is_empty(), "constants from nothing");
    let cases: [(&str, &[i32]); 8] = [
        ("bd://0.PLAYLIST:00800", &[800]),
        ("00801", &[801]),
        ("BDMV/PLAYLIST/00802.mpls", &[802]),
        ("12345 monkeys", &[]),
        ("0080", &[]),
        ("008000", &[]),
        ("bd://1.PLAYLIST:00001,bd://1.PLAYLIST:00002", &[1, 2]),
        ("abcde", &[]),
    ];
    for (s, want) in cases {
        assert_eq!(playlist_numbers_in(s), want, "{s:?}");
    }
    let mut s = new_syn(29);
    for n in [800, 801, 802, 1000, 5] {
        let name = s.free_names(1).remove(0);
        s.add_clip(&name, 10 * SEC, 600.0);
        let items = s.items(&[name.as_str()]);
        s.pl(n, SynPlaylist { items, ..Default::default() });
    }
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    s.first = j.clone();
    s.titles = vec![j];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), syn_bdjo("00000", &[5, 801]));
    s.extra.insert("BDMV/JAR/00000.jar".into(), syn_jar(&["bd://0.PLAYLIST:00800", "00801", "see 00802.mpls", "77777"], &[5, 1000, 40000]));
    s.extra.insert("BDMV/JAR/00001.jar".into(), b"PK\x03\x04 a damaged archive".to_vec());
    let d = s.open();
    let h = d.bdj_static_hints();
    let h = h.filter(|h| h.jars == 1 && h.classes == 1 && h.objects == 1 && h.hints.len() == 5);
    let Some(h) = h else { panic!("{:?}", d.bdj_static_hints()) };
    let x = h.hint(800);
    assert!(x.is_some_and(|x| x.locators == 1 && !x.listed), "800: {x:?}");
    let x = h.hint(801);
    assert!(x.is_some_and(|x| x.names == 1 && x.listed), "801: {x:?}");
    let x = h.hint(1000);
    assert!(x.is_some_and(|x| x.numbers == 1), "1000: {x:?}");
    assert!(h.hint(40000).is_none() && h.hint(77777).is_none(), "a playlist the disc does not have was reported");
}

#[test]
fn disc_meta() {
    let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE disclib [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<disclib xmlns="urn:BDA:bdmv;disclib"><di:discinfo xmlns:di="urn:BDA:bdmv;discinfo">
<di:title><di:name>A Film &amp; Its Sequel</di:name><di:numSets>1</di:numSets></di:title>
<di:description><di:tableOfContents>
<di:titleName titleNumber="1">Feature &xxe;</di:titleName><di:titleName titleNumber="2">Making of</di:titleName>
</di:tableOfContents></di:description></di:discinfo></disclib>"#;
    let mut s = new_syn(30);
    s.add_clip("00001", 10 * SEC, 600.0);
    let items = s.items(&["00001"]);
    s.pl(1, SynPlaylist { items, ..Default::default() });
    s.extra.insert("BDMV/META/DL/bdmt_fra.xml".into(), xml.replacen("A Film", "Un film", 1).into_bytes());
    s.extra.insert("BDMV/META/DL/bdmt_eng.xml".into(), xml.as_bytes().to_vec());
    let d = s.open();
    let m = d.meta().expect("metadata");
    assert!(
        m.name == "A Film & Its Sequel" && m.language == "eng" && m.titles[&2] == "Making of" && m.languages == ["eng", "fra"],
        "{m:?}"
    );
    assert!(!m.titles[&1].contains("root"), "an external entity was followed");
    assert!(parse_disc_meta(b"<a><b>").is_none() && parse_disc_meta(b"").is_none(), "metadata from nothing");
}
