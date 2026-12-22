// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! ZIP64 JAR files: the end-of-directory locator and record and the extra field of an entry.

use crate::index::{IndexObject, ObjectKind};
use crate::synth::*;

/// A disc whose one JAR is `jar`, naming playlists 800 and 801 and the number 1000.
fn disc_with_jar(seed: i64, jar: Vec<u8>) -> crate::open::Disc {
    let mut s = new_syn(seed);
    for n in [800, 801, 1000] {
        let name = s.free_names(1).remove(0);
        s.add_clip(&name, 10 * SEC, 600.0);
        let items = s.items(&[name.as_str()]);
        s.pl(n, SynPlaylist { items, ..Default::default() });
    }
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    s.first = j.clone();
    s.titles = vec![j];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), syn_bdjo("00000", &[801]));
    s.extra.insert("BDMV/JAR/00000.jar".into(), jar);
    s.open()
}

fn read(seed: i64, jar: Vec<u8>) -> (i32, i32, Vec<i32>) {
    let d = disc_with_jar(seed, jar);
    let h = d.bdj_static_hints().expect("hints");
    (h.jars, h.classes, h.hints.iter().map(|x| x.playlist).collect())
}

const STRS: [&str; 3] = ["bd://0.PLAYLIST:00800", "00801", "77777"];

#[test]
fn zip64_archive_is_read() {
    let plain = read(61, syn_jar(&STRS, &[1000]));
    assert_eq!(plain, (1, 1, vec![800, 801, 1000]));
    let wide = read(61, syn_jar64(&STRS, &[1000]));
    assert_eq!(wide, plain, "a ZIP64 archive reads as the plain one does");
}

#[test]
fn zip64_archive_with_data_in_front() {
    let mut jar = b"some bytes in front of the archive".to_vec();
    jar.extend(syn_jar64(&STRS, &[1000]));
    assert_eq!(read(62, jar), (1, 1, vec![800, 801, 1000]));
}

#[test]
fn zip64_damage_is_skipped_not_followed() {
    let good = syn_jar64(&STRS, &[1000]);
    // Every cut of the archive and every damaged byte near its end is survived.
    for n in 0..good.len() {
        let _ = read(63, good[..n].to_vec());
    }
    let len = good.len();
    for at in len - 120..len {
        for v in [0u8, 0xff, 0x7f] {
            let mut b = good.clone();
            b[at] = v;
            let _ = read(64, b);
        }
    }
    // A locator that points nowhere, and a record claiming absurd counts or offsets.
    let mut b = good.clone();
    let loc = len - 22 - 20;
    b[loc + 8..loc + 16].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(read(65, b.clone()).1, 1, "the record just before the locator is still found");
    let rec = len - 22 - 20 - 56;
    b[rec] = 0; // and with its signature gone, there is no directory
    assert_eq!(read(65, b).1, 0, "a locator pointing nowhere gave classes");
    let mut b = good.clone();
    let rec = len - 22 - 20 - 56;
    b[rec + 32..rec + 40].copy_from_slice(&u64::MAX.to_le_bytes());
    b[rec + 48..rec + 56].copy_from_slice(&(u64::MAX / 2).to_le_bytes());
    assert_eq!(read(66, b).1, 0, "an absurd record gave classes");
    // An entry whose ZIP64 extra field is cut short.
    let mut b = good.clone();
    let name = b"com/example/Menu.class";
    let at = b.windows(name.len()).rposition(|w| w == name).expect("name") + name.len();
    b[at + 2..at + 4].copy_from_slice(&4u16.to_le_bytes());
    assert_eq!(read(67, b).1, 0, "a cut-short extra field gave classes");
}

#[test]
fn zip64_record_whose_size_and_offset_overflow_is_refused() {
    let mut b = syn_jar64(&STRS, &[1000]);
    let rec = b.len() - 22 - 20 - 56;
    for at in [rec + 40, rec + 48] {
        b[at..at + 8].copy_from_slice(&i64::MAX.to_le_bytes());
    }
    assert!(crate::bdj::jdk_classes(&b).is_err());
}
