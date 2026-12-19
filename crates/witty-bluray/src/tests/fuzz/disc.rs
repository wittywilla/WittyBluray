// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The parsers read whatever is on a disc image, so no input may crash them. Each fuzzer runs the
//! seeds and a couple of thousand mutations of them (see `fuzz_run`), and checks more than "no
//! panic": what comes back must stay inside the limits the parsers promise.

use crate::bdjo::parse_bdj_object;
use crate::clpi::{Clip, MAX_EP_ENTRIES_PER_CLIP, MAX_STC_PER_CLIP, parse_clip};
use crate::heuristics::RankOptions;
use crate::index::parse_index;
use crate::meta::parse_disc_meta;
use crate::mobj::parse_movie_objects;
use crate::mpls::{MAX_MARKS, MAX_PLAY_ITEMS, MAX_PLAYLIST_STREAMS, MAX_STREAMS_PER_ITEM, parse_playlist};
use crate::nav::{Nav, NavOptions};
use crate::open::open_source;
use crate::synth::*;
use crate::ts::scan_lead;

const N: usize = 2000;

fn seeds_of(files: &std::collections::BTreeMap<String, Vec<u8>>, name: &str) -> Vec<Vec<u8>> {
    fuzz_seeds(&files[name])
}

#[test]
fn fuzz_parsers() {
    let mut seeds: Vec<Vec<u8>> = vec![
        b"INDX0200".to_vec(),
        b"MOBJ0200\0\0\0\0".to_vec(),
        b"MPLS0200\0\0\0\x3a\0\0\0\0".to_vec(),
        b"HDMV0200\0\0\0\0\0\0\0\0".to_vec(),
    ];
    seeds.extend([vec![0x16, 0, 0x10], vec![0x15, 0, 5, 0, 1]]);
    fuzz_run(&seeds, N, |b| {
        let _ = parse_index(b);
        let _ = parse_movie_objects(b);
        let _ = parse_playlist(1, b);
        let _ = parse_clip("00001", b);
        let _ = parse_bdj_object("00000", b);
    });
}

#[test]
fn fuzz_index() {
    let (_, files) = fuzz_seed_disc();
    let mut seeds = seeds_of(&files, "BDMV/index.bdmv");
    seeds.push(b"INDX0300".to_vec());
    fuzz_run(&seeds, N, |b| {
        let Ok(ix) = parse_index(b) else { return };
        assert!(ix.titles.len() <= 1000, "{} titles", ix.titles.len());
        for (i, t) in ix.titles.iter().enumerate() {
            assert!(t.number == i as i32 + 1 && t.object.bdj_name.len() <= 5 * 4, "title {i}: {t:?}");
        }
    });
}

#[test]
fn fuzz_movie_objects() {
    let (_, files) = fuzz_seed_disc();
    let seeds = seeds_of(&files, "BDMV/MovieObject.bdmv");
    fuzz_run(&seeds, N, |b| {
        let Ok(objs) = parse_movie_objects(b) else { return };
        let n: usize = objs.iter().map(|o| o.commands.len()).sum();
        assert!(n * 12 <= b.len(), "{n} commands from {} bytes", b.len());
        let d = crate::open::Disc {
            movie_objects: objs,
            index: crate::index::Index {
                first_play: hdmv(0),
                titles: vec![crate::index::Title { number: 1, object: hdmv(1), ..Default::default() }],
                ..Default::default()
            },
            ..Default::default()
        };
        for r in [d.first_play_reach(), d.title_reach(1), d.static_reach(&hdmv(0), false)] {
            assert!(
                r.objects.len() <= crate::mobj_static::MAX_REACH_OBJECTS && r.targets.len() <= crate::mobj_static::MAX_ABS_TARGETS,
                "{} objects, {} targets",
                r.objects.len(),
                r.targets.len()
            );
        }
    });
}

#[test]
fn fuzz_playlist() {
    let (_, files) = fuzz_seed_disc();
    let mut seeds = Vec::new();
    for n in ["00001", "00002", "00003", "00004"] {
        if let Some(b) = files.get(&format!("BDMV/PLAYLIST/{n}.mpls")) {
            seeds.extend(fuzz_seeds(b));
        }
    }
    seeds.extend(fuzz_seeds(&fx_mpls(&FxPlaylist { items: vec![whole("00001", 10.0, &[])], ss: true, ..Default::default() })));
    fuzz_run(&seeds, N, |b| {
        let Ok(pl) = parse_playlist(7, b) else { return };
        assert!(
            pl.items.len() <= MAX_PLAY_ITEMS && pl.marks.len() <= MAX_MARKS && pl.sub_paths.len() <= 255 && pl.extensions.len() <= 32,
            "{} items, {} marks, {} sub-paths, {} extensions",
            pl.items.len(),
            pl.marks.len(),
            pl.sub_paths.len(),
            pl.extensions.len()
        );
        let mut streams = 0;
        for (i, it) in pl.items.iter().enumerate() {
            let k = it.video.len()
                + it.audio.len()
                + it.pg.len()
                + it.ig.len()
                + it.sec_audio.len()
                + it.sec_video.len()
                + it.pip_pg.len()
                + it.dv.len();
            assert!(
                k <= MAX_STREAMS_PER_ITEM && !it.angles.is_empty() && it.angles.len() <= 10,
                "item {i}: {k} streams, {} angles",
                it.angles.len()
            );
            streams += k;
        }
        assert!(streams <= MAX_PLAYLIST_STREAMS, "{streams} streams");
        let total: f64 = pl.items.iter().map(|i| i.duration()).sum();
        let chs = pl.chapters().unwrap_or_default();
        for (i, c) in chs.iter().enumerate() {
            assert!(
                c.number == i as i32 + 1
                    && c.start >= 0.0
                    && c.start <= total + 0.001
                    && c.duration >= 0.0
                    && c.item < pl.items.len()
                    && (i == 0 || c.start > chs[i - 1].start),
                "chapter {i} of {} in {total:.3} s: {c:?}",
                chs.len()
            );
        }
        // Ranked by itself and beside a copy: never a pick that cannot play.
        let pl = std::sync::Arc::new(pl);
        let mut d = crate::open::Disc::default();
        d.playlists.insert(7, pl.clone());
        d.playlists.insert(8, pl);
        let r = d.analyze(&RankOptions::default());
        assert!(r.main.is_none() || r.candidate(r.main).is_some_and(|c| c.distinct > 0.0), "picked a playlist with nothing to play");
    });
}

fn check_clip(c: &Clip, size: usize) {
    let n: usize = c.ep_maps.iter().map(|m| m.entries.len()).sum();
    assert!(
        n <= MAX_EP_ENTRIES_PER_CLIP
            && n * 4 <= size
            && c.stc.len() <= MAX_STC_PER_CLIP
            && c.ep_maps.len() <= 32
            && c.programs.len() <= 255,
        "{n} entries, {} time bases, {} maps, {} programs from {size} bytes",
        c.stc.len(),
        c.ep_maps.len(),
        c.programs.len()
    );
    let d = c.duration();
    assert!(d >= 0.0 && !d.is_nan(), "duration {d}");
    for stc in -1..3 {
        for pts in [0, 45000, 1 << 31, 0xffff_ffff] {
            c.entry_at(c.video_pid(), stc, pts);
            c.entry_after(c.video_pid(), stc, pts);
        }
    }
    if let Some(s) = c.playable_seconds(size as i64 * 1000) {
        assert!(s >= 0.0 && !s.is_nan(), "playable {s}");
    }
    c.end_pts(0);
    c.stc_range(1);
}

#[test]
fn fuzz_clip() {
    let (s, files) = fuzz_seed_disc();
    let first = s.clips.keys().next().expect("a clip");
    let mut seeds = fuzz_seeds(&files[&format!("BDMV/CLIPINF/{first}.clpi")]);
    let stcs = [
        STCSeq { pcr_pid: 0x1001, start: 45000, end: 90000, ..Default::default() },
        STCSeq { pcr_pid: 0x1001, start_spn: 16, start: 45000, end: 90000, ..Default::default() },
    ];
    seeds.extend(fuzz_seeds(&build_clip(32, &stcs)));
    fuzz_run(&seeds, N, |b| {
        if let Ok(c) = parse_clip("00001", b) {
            check_clip(&c, b.len());
        }
    });
}

type STCSeq = crate::clpi::STCSequence;

/// Fuzzes the entry-point map alone: the bytes are the map of one stream, set behind a clip
/// header that is always valid, so the fuzzer spends its time on the coarse and fine tables.
#[test]
fn fuzz_ep_map() {
    let mut head = build_clip(4096, &[STCSeq { pcr_pid: 0x1001, start: 45000, end: 45000 * 600, ..Default::default() }]);
    let l = head.len() as u32;
    head[16..20].copy_from_slice(&l.to_be_bytes());
    let wrap = |n_coarse: u16, n_fine: u32, tables: &[u8]| -> Vec<u8> {
        let counts = 1u64 << 34 | u64::from(n_coarse) << 18 | u64::from(n_fine & 0x3ffff);
        let body = cat(&[&[0, 1], &be16(0x1011), &be16((counts >> 32) as usize), &be32(counts as u32), &be32(14), tables]);
        cat(&[&head, &be32((body.len() + 2) as u32), &be16(1), &body])
    };
    let mut s = new_syn(98);
    let c = s.add_clip("00001", 3 * SEC, 4000.0);
    c.ep_sec = 2;
    let c = c.clone();
    let whole = s.clpi(&c);
    let cpi = u32::from_be_bytes(whole[16..20].try_into().expect("four bytes")) as usize;
    // Each seed is (coarse count, fine count, tables) packed as 2 + 4 + tables bytes.
    let pack = |nc: u16, nf: u32, t: &[u8]| cat(&[&nc.to_be_bytes(), &nf.to_be_bytes(), t]);
    let seeds = vec![
        pack(1, 2000, &whole[cpi + 6 + 2 + 12..]),
        pack(2, 2, &cat(&[&be32(20), &be32(0), &be32(0), &be32(1 << 14), &be32(1 << 17), &be32(5 << 17 | 9), &be32(9 << 17 | 3)])),
        pack(65535, 262143, &cat(&[&be32(4), &be32(0xffff_c000)])),
    ];
    fuzz_run(&seeds, N, |p| {
        if p.len() < 6 {
            return;
        }
        let nc = u16::from_be_bytes([p[0], p[1]]);
        let nf = u32::from_be_bytes([p[2], p[3], p[4], p[5]]);
        let b = wrap(nc, nf, &p[6..]);
        let c = parse_clip("00001", &b).expect("a clip with a valid header and a damaged map must still parse");
        check_clip(&c, b.len());
    });
}

#[test]
fn fuzz_bdjo() {
    let (_, files) = fuzz_seed_disc();
    let seeds = seeds_of(&files, "BDMV/BDJO/00000.bdjo");
    fuzz_run(&seeds, N, |b| {
        let Ok(o) = parse_bdj_object("00000", b) else { return };
        assert!(
            o.playlists.len() <= 2047 && o.apps.len() <= 255 && o.cache.len() <= 255,
            "{} playlists, {} applications, {} cache items",
            o.playlists.len(),
            o.apps.len(),
            o.cache.len()
        );
        o.autostart();
    });
}

#[test]
fn fuzz_disc_meta() {
    let seeds: Vec<Vec<u8>> = vec![
        br#"<disclib><di:discinfo xmlns:di="urn:BDA:bdmv;discinfo"><di:title><di:name>X</di:name></di:title><di:tableOfContents><di:titleName titleNumber="1">Y</di:titleName></di:tableOfContents></di:discinfo></disclib>"#.to_vec(),
        br#"<!DOCTYPE a [<!ENTITY b "c">]><a>&b;"#.to_vec(),
    ];
    fuzz_run(&seeds, N, |b| {
        if let Some(m) = parse_disc_meta(b) {
            assert!(m.name.len() <= 512 && m.titles.len() <= 1000, "{}-byte name, {} titles", m.name.len(), m.titles.len());
        }
    });
}

/// The transport-stream scan reads whatever is in a clip.
#[test]
fn fuzz_ts() {
    let mut pkts = Vec::new();
    for (pid, pts) in [(0x1011u16, 900000u64), (0x1100, 891000), (0x1200, 855000)] {
        let mut p = vec![0u8; 192];
        p[4] = 0x47;
        p[5] = 0x40 | (pid >> 8) as u8;
        p[6] = pid as u8;
        p[7] = 0x10;
        p[10] = 1;
        p[11] = 0xe0;
        p[15] = 0x80;
        p[16] = 5;
        p[17] = 0x21 | (((pts >> 30) & 7) as u8) << 1;
        pkts.extend(p);
    }
    let seeds = fuzz_seeds(&pkts);
    fuzz_run(&seeds, N, |b| {
        let v = scan_lead(b, 0x1011, &[]);
        assert!((0.0..=95443.8).contains(&v) && !v.is_nan(), "lead {v}");
        scan_lead(b, 0x1011, &[0x1011, 0x1100]);
    });
}

/// Changes one file of a whole disc and opens it: the cross-checks and the backup repair see the
/// damage.
#[test]
fn fuzz_disc() {
    let (s, files) = fuzz_seed_disc();
    let names: Vec<&String> = files.keys().filter(|n| !n.contains("BACKUP")).collect();
    let src = s.source();
    let mut rnd = Rnd::new(5);
    for name in names {
        let mut seeds = vec![files[name].clone(), files[name][..files[name].len() / 2].to_vec()];
        seeds.extend(fuzz_seeds(&files[name]));
        let mut k = 0;
        fuzz_run(&seeds, 60, |b| {
            k += 1;
            let m = src.with_file(name, b, rnd.intn(2) == 0);
            if let Ok(d) = open_source(Box::new(m)) {
                let r = d.analyze(&RankOptions::default());
                let _ = r.explain();
                d.consistency();
                d.bdj_static_hints();
                if r.main.is_some() {
                    let ok = r.main.is_some_and(|m| d.playlists.contains_key(&m))
                        && r.candidate(r.main).is_some_and(|c| c.distinct > 0.0)
                        && r.confidence > 0.0
                        && r.confidence <= 1.0;
                    assert!(ok, "main {}: {:?}", crate::tests::Pl(r.main), r.candidate(r.main));
                }
                // The disc must always start: the navigator answers, whatever the damage.
                let _ = Nav::new(std::sync::Arc::new(d), NavOptions::default()).start();
            }
        });
    }
}
