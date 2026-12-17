// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Damage, truncation and hostile input: what a 1:1 copy that went wrong, or a file made to break
//! a parser, must not be able to do.

use crate::clpi::{MAX_EP_ENTRIES_PER_CLIP, parse_clip};
use crate::index::parse_index;
use crate::mobj::{MovieObject, parse_movie_objects};
use crate::mpls::{Mark, PlayItem, Playlist, parse_playlist};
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

// LEFT for the ranking port: the `Analyze` assertions (main 800, first play 800, the candidate's
// MissingClip flag).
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

    // Both copies of a playlist damaged the same way: it stays, flagged.
    write(dir, "BACKUP/PLAYLIST/00800.mpls", &bad);
    let d2 = open(dir).expect("opens");
    assert!(
        d2.consistency().iter().any(|x| x.kind == "clipMissing" && x.playlist == 800 && x.severity == "error"),
        "consistency does not name the missing clip: {:?}",
        d2.consistency()
    );
}

// LEFT for the ranking port: `Analyze(...).FirstPlay == 800`.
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

// LEFT for the ranking and navigation ports: the main playlist and `Nav::Start` of a movie-only copy.
#[test]
fn movie_only_folders() {
    let (mut s, _film) = small_disc(24);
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
/// must not make room for 12 GB of commands. (Go counted allocations; here the parse must fail
/// quickly and cheaply.)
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
