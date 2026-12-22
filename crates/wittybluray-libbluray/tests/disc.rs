// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The libbluray built into the helper, on made-up discs: it agrees with WittyBluray, and holds up against
//! files that are damaged.

use std::path::Path;
use std::process::Command;

use witty_bluray::heuristics::RankOptions;
use witty_bluray::libbluray::{self, link::Said};
use witty_bluray::{Disc, open, synth};
use wittybluray_libbluray::Bundled;

/// Asks as the module does: a copy of the disc's navigation files, in a folder.
fn ask(d: &Disc) -> libbluray::Info {
    let dir = tempfile::tempdir().unwrap();
    libbluray::export(d, dir.path()).expect("the navigation files are copied");
    libbluray::read_folder(&Bundled, dir.path()).expect("libbluray reads them")
}

/// It may pick the feature or leave playlists out by its own rules. Everything else has to agree: lengths,
/// chapters, chapter times and angles.
#[test]
fn it_reads_a_folder_and_an_image_as_wittybluray_does() {
    let (dir, feature) = synth::synth_folder(41);
    let (_keep, image, _) = synth::synth_image(41);
    for path in [dir.path().to_path_buf(), image] {
        let d = open(&path).expect("open");
        let info = ask(&d);
        assert_eq!(info.version, "1.5.0");
        assert!(info.titles.iter().any(|t| t.playlist == feature && t.chapter_starts.len() > 1), "{info:?}");
        let r = d.analyze(&RankOptions { second_opinion: Some(info.second_opinion()), ..Default::default() });
        for x in &r.second_opinion.as_ref().expect("it was compared").disagreements {
            assert!(matches!(x.field.as_str(), "main" | "present"), "{path:?}: libbluray disagrees: {x:?}");
        }
    }
}

/// Files that are cut short or changed end in an answer. This runs the program itself, since a fault in the C
/// code would end the test.
#[test]
fn damaged_files_are_an_answer() {
    let (dir, _) = synth::synth_folder(43);
    let d = open(dir.path()).expect("open");
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    for round in 0..40 {
        let copy = tempfile::tempdir().unwrap();
        libbluray::export(&d, copy.path()).unwrap();
        damage(copy.path(), round % 2 == 0, &mut next);
        let out = Command::new(env!("CARGO_BIN_EXE_wittybluray-libbluray")).arg(copy.path()).output().unwrap();
        assert!(out.status.success(), "round {round}: {:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice::<Said>(&out.stdout).expect("an answer");
    }
}

fn damage(dir: &Path, cut: bool, next: &mut impl FnMut() -> usize) {
    // In one order on every system, so that each tries the same damage.
    let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            damage(&p, cut, next);
            continue;
        }
        let mut b = std::fs::read(&p).unwrap();
        if b.is_empty() {
            continue;
        }
        if cut {
            b.truncate(next() % b.len());
        } else {
            for _ in 0..8 {
                let at = next() % b.len();
                b[at] = next() as u8;
            }
        }
        std::fs::write(&p, b).unwrap();
    }
}

/// The program holds no decryption library's name to load, and no Java's.
#[test]
fn it_can_load_no_decryption_library() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_wittybluray-libbluray")).unwrap();
    for name in ["libaacs", "libbdplus", "libmmbd", "LIBAACS_PATH", "LIBBDPLUS_PATH", "libjvm"] {
        // The whole string, as a loader is given it: a debug build also holds the names of the header's fields.
        let text = format!("{name}\0");
        assert!(!program.windows(text.len()).any(|w| w == text.as_bytes()), "{name} is in the program");
    }
}
