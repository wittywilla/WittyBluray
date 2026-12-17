// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use crate::bdjo::{parse_bdj_object, safe_name};
use crate::clpi::{Clip, EPEntry, EPMap, STCSequence};
use crate::index::{IndexObject, ObjectKind, parse_index};
use crate::mobj::MovieObject;
use crate::open::{ALIGNED_UNIT, open};
use crate::synth::*;
use crate::ts::PACKET_SIZE;
use std::collections::BTreeMap;

#[test]
fn index_with_bdj() {
    let bdj = |n: &str| IndexObject { kind: ObjectKind::Bdj, bdj_name: n.into(), ..Default::default() };
    let b = build_index("0200", &bdj("00000"), &bdj("00001"), &[hdmv(3), bdj("00002")]);
    let ix = parse_index(&b).expect("parses");
    assert!(
        ix.first_play.bdj_name == "00000"
            && ix.top_menu.bdj_name == "00001"
            && ix.titles.len() == 2
            && ix.titles[0].object.movie_object == 3
            && ix.titles[1].object.bdj_name == "00002",
        "{ix:?}"
    );
}

type Files = BTreeMap<String, Vec<u8>>;

fn files(list: Vec<(&str, Vec<u8>)>) -> Files {
    list.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn stc() -> STCSequence {
    STCSequence { start: 45000, end: 45000 * 100, ..Default::default() }
}

fn good_playlist() -> Vec<u8> {
    build_mpls(1, 0, &one_item(), &[])
}

#[test]
fn backup_and_layouts() {
    let good = good_playlist();
    let play1 = || MovieObject { commands: vec![play(1)], ..Default::default() };
    let base = || {
        files(vec![
            ("BDMV/index.bdmv", build_index("0200", &hdmv(0), &hdmv(0), &[])),
            ("BDMV/MovieObject.bdmv", build_mobj(&[play1()])),
            ("BDMV/PLAYLIST/00001.mpls", good.clone()),
            ("BDMV/CLIPINF/00001.clpi", build_clip(32, &[stc()])),
            ("BDMV/STREAM/00001.m2ts", stream(32)),
        ])
    };
    // A damaged index, and a playlist only the backup still has.
    let mut f = base();
    f.insert("BDMV/BACKUP/index.bdmv".into(), f["BDMV/index.bdmv"].clone());
    f.insert("BDMV/index.bdmv".into(), b"damaged".to_vec());
    f.remove("BDMV/PLAYLIST/00001.mpls");
    f.insert("BDMV/BACKUP/PLAYLIST/00001.mpls".into(), good.clone());
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(
        d.playlist(1).is_some() && d.index.first_play.kind == ObjectKind::Hdmv && d.damaged.is_empty(),
        "backup: {:?} damaged {:?}",
        d.index,
        d.damaged
    );
    // Everything damaged and no backup: the clip still plays.
    let mut f = base();
    f.insert("BDMV/index.bdmv".into(), b"damaged".to_vec());
    f.insert("BDMV/MovieObject.bdmv".into(), b"damaged".to_vec());
    f.insert("BDMV/PLAYLIST/00001.mpls".into(), b"damaged".to_vec());
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(d.playlist(1).is_some() && !d.damaged.is_empty(), "recovery: {:?}", d.playlists);
    // AVCHD on a camcorder card, with 8.3 names under PRIVATE.
    let f = files(vec![
        ("PRIVATE/AVCHD/BDMV/INDEX.BDM", build_index("0100", &hdmv(0), &hdmv(0), &[])),
        ("PRIVATE/AVCHD/BDMV/MOVIEOBJ.BDM", build_mobj(&[play1()])),
        ("PRIVATE/AVCHD/BDMV/PLAYLIST/00001.MPL", good.clone()),
        ("PRIVATE/AVCHD/BDMV/CLIPINF/00001.CPI", build_clip(32, &[stc()])),
        ("PRIVATE/AVCHD/BDMV/STREAM/00001.MTS", stream(32)),
    ]);
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(d.playlist(1).is_some() && d.clip("00001").is_some(), "AVCHD: {:?} {:?}", d.playlists, d.clips);
    let ext = d.clip_extents("00001").expect("extents");
    assert!(ext.len() == 1 && ext[0].path.to_uppercase().ends_with(".MTS"), "AVCHD stream: {ext:?}");
    // A BDAV recording has clips and no program.
    let f = files(vec![
        ("BDAV/info.bdav", b"BDAV".to_vec()),
        ("BDAV/CLIPINF/00007.clpi", build_clip(32, &[stc()])),
        ("BDAV/STREAM/00007.m2ts", stream(32)),
    ]);
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(d.recording && d.playlist(7).is_some() && d.main_playlist().is_none_or(|p| p.number == 7), "BDAV: {:?}", d.playlists);
    // Names in the wrong case, as a copy from another system leaves them.
    let f: Files = base().into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(d.playlist(1).is_some(), "lower case: {:?}", d.playlists);
}

#[test]
fn main_playlist_decoys() {
    let at = |clip: &str, from: u32, to: u32| TestItem {
        clip: clip.into(),
        in_: 45000 * from,
        out: 45000 * to,
        audio: vec![0x1100],
        ..Default::default()
    };
    let real = vec![at("00001", 1, 500), at("00002", 500, 1000)];
    let shuffled = vec![real[1].clone(), real[0].clone()];
    let looped: Vec<TestItem> = (0..6).map(|_| real[0].clone()).collect();
    let missing = vec![at("00009", 1, 9000)];
    let past = vec![at("00001", 1, 5000)];
    let mut f = files(vec![
        ("BDMV/index.bdmv", build_index("0200", &hdmv(0), &hdmv(0), &[])),
        ("BDMV/MovieObject.bdmv", build_mobj(&[MovieObject { commands: vec![play(5)], ..Default::default() }])),
        ("BDMV/PLAYLIST/00001.mpls", build_mpls(1, 0, &shuffled, &[])),
        ("BDMV/PLAYLIST/00002.mpls", build_mpls(1, 0, &looped, &[])),
        ("BDMV/PLAYLIST/00003.mpls", build_mpls(1, 0, &missing, &[])),
        ("BDMV/PLAYLIST/00004.mpls", build_mpls(1, 0, &past, &[])),
        ("BDMV/PLAYLIST/00005.mpls", build_mpls(1, 0, &real, &[])),
        ("BDMV/CLIPINF/00001.clpi", build_clip(32, &[STCSequence { start: 45000, end: 45000 * 500, ..Default::default() }])),
        ("BDMV/CLIPINF/00002.clpi", build_clip(32, &[STCSequence { start: 45000 * 500, end: 45000 * 1000, ..Default::default() }])),
        ("BDMV/STREAM/00001.m2ts", stream(32)),
        ("BDMV/STREAM/00002.m2ts", stream(32)),
    ]);
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    let pl = d.main_playlist();
    assert!(pl.is_some_and(|p| p.number == 5), "main playlist {pl:?}");
    // With no program to name it, the clips that meet in time win.
    f.insert("BDMV/PLAYLIST/00001.mpls".into(), build_mpls(1, 0, &real, &[]));
    f.insert("BDMV/PLAYLIST/00005.mpls".into(), build_mpls(1, 0, &shuffled, &[]));
    f.insert("BDMV/MovieObject.bdmv".into(), build_mobj(&[]));
    let dir = write_disc(&f);
    let d2 = open(dir.path()).expect("opens");
    let pl = d2.main_playlist();
    assert!(pl.is_some_and(|p| p.number == 1), "seams: {pl:?}");
}

#[test]
fn audio_only_disc() {
    // A playlist with no video stream is a music disc's feature.
    let mut pl = crate::mpls::parse_playlist(1, &good_playlist()).expect("parses");
    pl.items[0].video = Default::default();
    let pl = std::sync::Arc::new(pl);
    let mut d = crate::open::Disc::default();
    d.playlists.insert(1, pl.clone());
    d.clips.insert("00001".into(), std::sync::Arc::new(crate::clpi::Clip { name: "00001".into(), ..Default::default() }));
    assert!(d.main_playlist().is_some_and(|m| std::sync::Arc::ptr_eq(m, &pl)), "no feature on an audio-only disc");
}

fn encrypted_stream(units: usize) -> Vec<u8> {
    let mut b = vec![0u8; units * ALIGNED_UNIT];
    for (i, x) in b.iter_mut().enumerate() {
        *x = (i * 7 + (i >> 8)) as u8; // noise; never mind the odd 0x47
    }
    for u in 0..units {
        let o = u * ALIGNED_UNIT;
        b[o] = 0xc0;
        b[o + 4] = 0x47;
    }
    b
}

#[test]
fn encryption_detection() {
    let clear = stream(32 * 8);
    let mkfiles = |data: &[u8], aacs: bool| {
        let mut f = files(vec![
            ("BDMV/index.bdmv", build_index("0200", &hdmv(0), &hdmv(0), &[])),
            ("BDMV/MovieObject.bdmv", build_mobj(&[MovieObject { commands: vec![play(1)], ..Default::default() }])),
            ("BDMV/PLAYLIST/00001.mpls", good_playlist()),
            ("BDMV/CLIPINF/00001.clpi", build_clip((data.len() / PACKET_SIZE) as u32, &[stc()])),
            ("BDMV/STREAM/00001.m2ts", data.to_vec()),
        ]);
        if aacs {
            f.insert("AACS/Unit_Key_RO.inf".into(), vec![1]);
        }
        f
    };
    let cases: Vec<(&str, Vec<u8>, bool, bool)> = vec![
        ("clear", clear.clone(), false, false),
        ("decrypted copy that kept the AACS folder", clear.clone(), true, false),
        ("encrypted", encrypted_stream(8), true, true),
        ("encrypted with its AACS folder removed", encrypted_stream(8), false, true),
    ];
    for (name, data, aacs, encrypted) in cases {
        let dir = write_disc(&mkfiles(&data, aacs));
        let d = open(dir.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(d.encrypted, encrypted, "{name}: encrypted");
    }
    // A clear start in front of an encrypted middle is still encrypted.
    let mix = [stream(32 * 64), encrypted_stream(64)].concat();
    let dir = write_disc(&mkfiles(&mix, false));
    let d = open(dir.path()).expect("opens");
    assert!(d.encrypted, "clear intro, encrypted film");
    // A BD+ program is noted.
    let mut f = mkfiles(&clear, false);
    f.insert("BDSVM/00000.svm".into(), vec![1]);
    let dir = write_disc(&f);
    let d = open(dir.path()).expect("opens");
    assert!(d.bd_plus && !d.encrypted, "BD+: {} {}", d.bd_plus, d.encrypted);
}

#[test]
fn multiple_time_bases() {
    let e = |pts: u32, spn: u32| EPEntry { pts, spn, angle_change: false };
    let c = Clip {
        packets: 1000,
        stc: vec![
            STCSequence { id: 0, start_spn: 0, start: 45000, end: 45000 * 10, ..Default::default() },
            STCSequence { id: 1, start_spn: 500, start: 45000, end: 45000 * 10, ..Default::default() },
        ],
        ep_maps: vec![EPMap { pid: 0x1011, entries: vec![e(45000, 0), e(45000 * 5, 100), e(45000, 500), e(45000 * 5, 600)] }],
        ..Default::default()
    };
    assert_eq!(c.entry_at(0x1011, 1, 45000 * 6).map(|e| e.spn), Some(600), "second time base");
    assert_eq!(c.entry_at(0x1011, 0, 45000 * 6).map(|e| e.spn), Some(100), "first time base");
    // A stream with no map of its own falls back on the clip's map.
    assert_eq!(c.entry_at(0x1100, 1, 45000 * 6).map(|e| e.spn), Some(600), "audio only");
    assert!(c.end_pts(1) == 45000 * 10 && Clip::default().end_pts(0) == 0, "end_pts");
}

#[test]
fn bdj_object() {
    let mut b = Vec::new();
    b.extend(b"BDJO0200");
    b.extend([0u8; 40]);
    b.extend(cat(&[&be32(10), b"*****", &[0x3c], &[0u8; 4]])); // terminal info: config 3, both masks
    b.extend(cat(&[&be32(14), &[1, 0], &[1], b"00000", b"*.*", &[0u8; 3]]));
    b.extend(cat(&[&be32(10), &be32(2 << 21 | 1 << 19), b"00004", &[0], b"00007", &[0]]));
    // One application.
    let mut app = cat(&[&[1, 0x10], &be32(0x5678_9abc), &be16(0x4001), &[0u8; 10], &be16(1 << 12), &[0, 1, 1, 0, 0, 0], &[200, 0x70]]);
    app.extend(cat(&[&be16(8), b"eng", &[4], b"Menu"]));
    app.extend([0, 0]); // no icon (length 0, then padding)
    app.extend([0, 0]); // icon flags
    app.push(5);
    app.extend(b"00000");
    app.extend([0, 0]); // classpath
    app.push(7);
    app.extend(b"a.b.Foo");
    app.extend([3, 2, b'h', b'i']);
    b.extend(cat(&[&be32((app.len() + 2) as u32), &[1, 0], &app]));
    b.extend(be32(0xffe0_0000));
    b.extend(be16(3));
    b.extend(b"a;b");
    let o = parse_bdj_object("00000", &b).expect("parses");
    assert!(o.default_font.is_empty() && o.havi_config == 3 && o.menu_call_mask && o.title_search_mask, "terminal: {o:?}");
    assert!(o.cache.len() == 1 && o.cache[0].name == "00000" && o.cache[0].lang == "*.*" && !o.cache[0].dir, "cache: {:?}", o.cache);
    assert!(o.playlists.len() == 2 && o.playlists[1] == 7 && !o.access_to_all && o.autostart_first, "playlists: {o:?}");
    assert_eq!(o.apps.len(), 1, "apps: {:?}", o.apps);
    let a = &o.apps[0];
    assert!(
        a.control == 1
            && a.type_ == 1
            && a.org == 0x5678_9abc
            && a.id == 0x4001
            && a.priority == 200
            && a.names["eng"] == "Menu"
            && a.base_dir == "00000"
            && a.initial_class == "a.b.Foo"
            && a.params == ["hi"],
        "app: {a:?}"
    );
    assert!(o.key_interest == 0xffe0_0000 && o.file_access.len() == 2 && o.autostart().len() == 1, "rest: {o:?}");
    assert!(!safe_name("../x") && !safe_name("") && safe_name("00000"), "safe_name");
}
