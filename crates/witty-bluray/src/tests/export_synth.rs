// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Synthetic discs for other projects' tests. A server or a player that uses this engine through
//! its helper can't import the generator: it is test code of this crate. So some of the
//! scenarios are written out, on request, as discs on disk with what the right answer for each
//! is:
//!
//! ```text
//! WITTYBLURAY_SYNTH_OUT=<folder> cargo test -p witty-bluray export_synthetic_discs
//! ```
//!
//! `<folder>/expected.json` lists them (`SynthDisc`). Every disc is opened again from where it
//! was written and has to pass its scenario's own checks before it is listed, so a list that
//! exists is a list of discs this engine gets right. Without the variable the test does nothing.

use std::path::Path;

use super::scenarios::{Scenario, scenarios};
use crate::heuristics::RankOptions;
use crate::open::open;
use crate::synth::*;

fn verify(sc: &Scenario, path: &Path, film: &[String]) -> SynthDisc {
    let d = open(path).unwrap_or_else(|e| panic!("{}: {e}", sc.name));
    let r = d.analyze(&RankOptions::default());
    // A failing check panics: say which disc it was.
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (sc.check)(&d, &r, film)));
    assert!(checked.is_ok(), "{}, written to {}, is not ranked as its scenario says:\n{}", sc.name, path.display(), r.explain());
    let mut e = SynthDisc {
        name: sc.name.into(),
        main: r.main.expect("every scenario has a feature"),
        film: film.to_vec(),
        play_all: r.play_all,
        decoys: r.decoys.len() as i32,
        playlists: d.playlists.len() as i32,
        chapters: r.chapters.len() as i32,
        ..Default::default()
    };
    if let Some(pl) = r.main.and_then(|m| d.playlist(m)) {
        e.feature_sec = d.playlist_duration(pl);
    }
    e.editions = r.editions.iter().map(|x| x.playlist).collect();
    e.episodes = r.episodes.iter().map(|x| x.playlist).collect();
    e.play_all_starts = r.play_all_parts.iter().map(|p| p.start).collect();
    e
}

#[test]
fn export_synthetic_discs() {
    let Ok(out) = std::env::var(ENV_SYNTH_OUT) else {
        eprintln!("set {ENV_SYNTH_OUT} to a folder to write the synthetic discs there");
        return;
    };
    let out = Path::new(&out);
    std::fs::create_dir_all(out).expect("create the folder");
    let mut list = Vec::new();
    let mut found = 0;
    for sc in scenarios() {
        let Some(&(_, slug, folder, image)) = EXPORTED.iter().find(|x| x.0 == sc.name) else { continue };
        found += 1;
        let (s, film) = (sc.build)();
        let s = s.shrink();
        if folder {
            let dir = out.join(slug);
            let _ = std::fs::remove_dir_all(&dir);
            s.write_folder_at(&dir);
            let mut entry = verify(&sc, &dir, &film);
            entry.path = slug.into();
            list.push(entry);
        }
        if image {
            let img = out.join(format!("{slug}.iso"));
            write_udf_image(&img, "SYNTHETIC", &s.udf_files(false), &UdfOptions::default());
            let mut entry = verify(&sc, &img, &film);
            entry.name = format!("{}, as an image", sc.name);
            entry.path = format!("{slug}.iso");
            entry.image = true;
            list.push(entry);
        }
    }
    assert_eq!(found, EXPORTED.len(), "{found} of {} scenarios were found by name", EXPORTED.len());
    let mut b = serde_json::to_vec_pretty(&list).expect("json");
    b.push(b'\n');
    std::fs::write(out.join("expected.json"), b).expect("write expected.json");
}
