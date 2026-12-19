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
            r.main == Some(800) && r.first_play == Some(800) && same_clips(d.main_playlist().map(|p| &**p), &film),
            "{name}: main {}, first play {}\n{}",
            crate::tests::Pl(r.main),
            crate::tests::Pl(r.first_play),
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
    // (Seed 34: with six reels, other seeds can make two of the forty permuted decoys repeat each
    // other, which makes one a duplicate rather than a decoy.)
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
        r.main == Some(1) && r.decoys.len() == 40 && r.uhd && r.hdr == "HDR10" && c.size == total,
        "main {}, {} decoys, UHD {}, HDR {:?}, size {} of {total}\n{}",
        crate::tests::Pl(r.main),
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

/// ECMA-167's own example: the CRC of 0x70 0x6A 0x77 is 0x3299; and the usual check value.
#[test]
fn udf_crc_matches_the_standard() {
    assert_eq!(udf_crc(&[0x70, 0x6a, 0x77]), 0x3299);
    assert_eq!(udf_crc(b"123456789"), 0x31c3);
    assert_eq!(udf_crc(b""), 0);
}

/// Every descriptor the writer makes carries a good checksum and CRC, as a strict reader asks, and
/// its tag says where it lies.
#[test]
fn udf_descriptor_tags_are_sealed() {
    let (s, _film) = small_disc(31);
    let cases = [
        UdfOptions::default(),
        UdfOptions { chain_ads: 1, ..Default::default() },
        UdfOptions { embed: vec!["BDMV/INDEX.BDMV".into()], ..Default::default() },
    ];
    for opt in cases {
        let (_dir, img, _) = s.write_udf("SYNTH_DISC", false, &opt);
        let raw = std::fs::read(&img).expect("the image");
        let mut seen = std::collections::BTreeMap::<u16, usize>::new();
        let mut check = |sector: usize, at: usize, b: &[u8]| {
            let id = u16::from_le_bytes([b[0], b[1]]);
            let sum = b[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |a, (_, x)| a.wrapping_add(*x));
            assert_eq!(b[4], sum, "tag {id} at sector {sector}+{at}: checksum");
            let len = usize::from(u16::from_le_bytes([b[10], b[11]]));
            assert!(len > 0 && 16 + len <= b.len(), "tag {id} at sector {sector}+{at}: CRC length {len}");
            assert_eq!(u16::from_le_bytes([b[8], b[9]]), udf_crc(&b[16..16 + len]), "tag {id} at sector {sector}+{at}: CRC");
            *seen.entry(id).or_default() += 1;
        };
        for (n, sec) in raw.chunks(2048).enumerate() {
            if sec.len() < 2048 || u16::from_le_bytes([sec[2], sec[3]]) != 3 {
                continue;
            }
            let id = u16::from_le_bytes([sec[0], sec[1]]);
            if matches!(id, 1 | 2 | 5 | 6 | 8 | 256 | 258 | 266) {
                check(n, 0, sec);
            } else if id == 257 {
                // A directory's block: descriptors one after another.
                let mut at = 0;
                while at + 38 <= sec.len()
                    && u16::from_le_bytes([sec[at + 2], sec[at + 3]]) == 3
                    && u16::from_le_bytes([sec[at], sec[at + 1]]) == 257
                {
                    let l = (38 + usize::from(u16::from_le_bytes([sec[at + 36], sec[at + 37]])) + usize::from(sec[at + 19]))
                        .next_multiple_of(4);
                    check(n, at, &sec[at..at + l]);
                    at += l;
                }
            }
        }
        for id in [1u16, 2, 5, 6, 8, 256, 257, 266] {
            assert!(seen.contains_key(&id), "no descriptor {id} was found: {seen:?}");
        }
    }
}
