// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use crate::heuristics::RankOptions;
use crate::open::open;
use crate::synth::*;
use crate::ts::ClipReader;

/// An image reads the same as the folder it was made from, and its stream files are where the
/// image says, byte for byte.
#[test]
fn udf_image() {
    let (mut s, film) = small_disc(31);
    s.extra.insert("AACS_NOT/readme.txt".into(), b"not an AACS folder".to_vec());
    let cases: Vec<(&str, UdfOptions)> = vec![
        ("plain", UdfOptions::default()),
        ("metadata mirror", UdfOptions { break_metadata_file: true, ..Default::default() }),
        ("chained descriptors", UdfOptions { chain_ads: 1, ..Default::default() }),
        (
            "small files in entries",
            UdfOptions { embed: vec!["BDMV/INDEX.BDMV".into(), "BDMV/MOVIEOBJECT.BDMV".into()], ..Default::default() },
        ),
    ];
    for (name, opt) in cases {
        let (dir, img, where_) = s.write_udf("SYNTH_DISC", false, &opt);
        let d = open(&img).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            d.label == "SYNTH_DISC" && d.playlists.len() == s.playlists.len() && d.clips.len() == s.clips.len(),
            "{name}: label {:?}, {} playlists, {} clips; damaged {:?}",
            d.label,
            d.playlists.len(),
            d.clips.len(),
            d.damaged
        );
        assert!(d.damaged.is_empty() && d.from_backup.is_empty(), "{name}: damaged {:?}, from backup {:?}", d.damaged, d.from_backup);
        assert!(!d.encrypted && !d.aacs_folder, "{name}: encrypted {}, AACS folder {}", d.encrypted, d.aacs_folder);
        let r = d.analyze(&RankOptions::default());
        assert!(
            r.main == 800 && r.first_play == 800 && same_clips(d.main_playlist().map(|p| &**p), &film),
            "{name}: main {}, first play {}\n{}",
            r.main,
            r.first_play,
            r.explain()
        );
        let raw = std::fs::read(&img).expect("the image");
        for n in &film {
            let ext = d.clip_extents(n).unwrap_or_else(|e| panic!("{name}: clip {n}: {e}"));
            let want = &where_[&format!("BDMV/STREAM/{n}.m2ts")];
            assert!(ext.len() == 1 && ext[0].offset == want[0] && ext[0].length == want[1], "{name}: clip {n}: {ext:?}, want {want:?}");
            let got = &raw[ext[0].offset as usize..(ext[0].offset + ext[0].length) as usize];
            assert!(got == stream(got.len() / 192).as_slice(), "{name}: clip {n} reads other bytes than were written");
            // Reading through the image gives the same bytes.
            let mut cr = ClipReader::new(d.clip_image(n).expect("an image"));
            let mut buf = vec![0u8; 192 * 4];
            let (k, _) = cr.read_at(&mut buf, 0);
            assert!(k == buf.len() && buf[4] == 0x47 && buf[192 + 4] == 0x47, "{name}: clip {n}: {k} bytes");
        }
        for x in d.consistency() {
            assert!(x.kind == "bitrate", "{name}: inconsistency: {x:?}"); // the test's stream files are a few packets long
        }
        drop(dir);
    }
}

/// An image the size of a 100 GB Ultra HD disc: stream files far past 4 GB (each in many
/// extents), and the image itself past what 32 bits of sectors times 512 would hold.
#[test]
fn udf_image_of_ultra_hd_size() {
    if cfg!(windows) || std::env::var_os("WITTYBLURAY_SKIP_BIG").is_some() {
        return; // needs a file system with sparse files
    }
    // (Go used seed 32; this generator's random numbers differ, and with six reels two of the
    // forty permuted decoys repeated each other under it, which makes one a duplicate rather than a decoy.)
    let mut s = new_syn(34);
    s.version = "0300".into();
    let film = s.film(6, 1150.0, Evidence { layout: true, ..Default::default() });
    for n in &film {
        let c = s.clips.get_mut(n).expect("clip");
        c.coding = 0x24;
        c.format = 8;
        c.packets = (((f64::from(c.end - c.start) / 45000.0) * 11.5e6) as i64 / 192) as u32; // 92 Mbit/s
    }
    s.feature(1, &film).hdr = 1;
    s.decoys(&film, 40, 2, &["permute"]);
    let (dir, img, where_) = s.write_udf("UHD_SYNTH", true, &UdfOptions { chain_ads: 5, ..Default::default() });
    let len = std::fs::metadata(&img).expect("the image").len();
    assert!(len >= 70 << 30, "the image is only {len} bytes");
    let d = open(&img).expect("opens");
    let mut total = 0;
    for n in &film {
        let ext = d.clip_extents(n).expect("extents");
        let mut size = 0;
        for (i, e) in ext.iter().enumerate() {
            size += e.length;
            let w = &where_[&format!("BDMV/STREAM/{n}.m2ts")];
            assert_eq!(e.offset, w[2 * i], "clip {n}, extent {i}");
        }
        let want = s.clips[n].file_size();
        assert!(size == want && want >= 8 << 30 && ext.len() >= 9, "clip {n}: {size} bytes in {} extents, want {want}", ext.len());
        total += size;
    }
    // The last clip begins some 56 GB into the file, and reads there.
    let last = d.clip_extents(&film[film.len() - 1]).expect("extents");
    assert!(last[0].offset >= 48 << 30, "the last clip starts at {}", last[0].offset);
    let mut cr = ClipReader::new(d.clip_image(&film[film.len() - 1]).expect("an image"));
    let mut buf = vec![0u8; 192 * 4];
    let (n, _) = cr.read_at(&mut buf, 0);
    assert!(
        n == buf.len() && buf[4] == 0x47 && buf[192 + 4] == 0x47,
        "reading the last clip's first packets: {n} bytes, sync {:x}",
        buf[4]
    );
    let r = d.analyze(&RankOptions::default());
    let c = r.candidate(1).expect("candidate 1");
    assert!(
        r.main == 1 && r.decoys.len() == 40 && r.uhd && r.hdr == "HDR10" && c.size == total,
        "main {}, {} decoys, UHD {}, HDR {:?}, size {} of {total}\n{}",
        r.main,
        r.decoys.len(),
        r.uhd,
        r.hdr,
        c.size,
        r.explain()
    );
    assert!(c.continuity >= 0.79, "the layout on the disc was not used: continuity {}", c.continuity);
    assert!(!d.encrypted && d.consistency().is_empty(), "encrypted {}, inconsistencies {:?}", d.encrypted, d.consistency());
    drop(dir);
}
