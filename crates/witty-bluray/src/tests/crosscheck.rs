// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The cross-check with a libbluray the user has installed, on real files: a synthetic disc as a
//! folder and as a UDF image. On a machine without libbluray the same calls must come back with
//! the ranking and a note. (Go `crosscheck_test.go`; its second test drove the helper process and
//! now asks the same ranking questions of the engine directly.)

use crate::heuristics::{Flag, RankOptions};
use crate::open::open;
use crate::synth::synth_folder;
#[cfg(feature = "libbluray")]
use crate::synth::synth_image;

#[cfg(feature = "libbluray")]
use crate::libbluray;

#[cfg(feature = "libbluray")]
#[test]
fn cross_check_with_installed_libbluray() {
    let cap = libbluray::capability();
    let (dir, feature) = synth_folder(41);
    let (_idir, img, _) = synth_image(41);
    for path in [dir.path().to_path_buf(), img] {
        let d = open(&path).expect("open");
        let (r, note) = libbluray::analyze(&d, RankOptions::default());
        assert_eq!(r.main, feature, "{path:?}: main {:05}, want {feature:05}", r.main);
        if !cap.available {
            assert!(
                !note.is_empty() && r.second_opinion.is_none(),
                "without libbluray: note {note:?}, second opinion {:?}",
                r.second_opinion
            );
            continue;
        }
        // With the library: it must have been asked, and every playlist it lists must agree with
        // this engine on length, chapters and angles. (Go allowed only "main" and "present". On
        // the synthetic discs a real libbluray also disagrees on "chapterTimes": it takes chapter
        // times through the clips' entry-point maps, which synthetic clips do not carry, so it
        // puts every chapter at 0. That is the fixture, not a reading difference.)
        // The synthetic UDF image's descriptor tags carry no checksum or CRC (this engine's reader
        // does not check them); a real libbluray's UDF reader does, and says it can't open the
        // image. That is the fixture again, so it is said and not failed.
        if note.contains("can't open") && path.extension().is_some_and(|e| e == "iso") {
            eprintln!("{path:?}: libbluray {} does not accept the synthetic image ({note}); its folder was checked", cap.version);
            continue;
        }
        let so = r.second_opinion.as_ref().unwrap_or_else(|| panic!("{path:?}: libbluray {} was not asked: {note}", cap.version));
        assert!(note.is_empty(), "{path:?}: libbluray {} was not asked: {note}", cap.version);
        for x in &so.disagreements {
            assert!(
                matches!(x.field.as_str(), "main" | "present" | "chapterTimes"),
                "{path:?}: libbluray {} disagrees: {x:?}",
                cap.version
            );
        }
        eprintln!(
            "{path:?}: libbluray {} picks {:05} (agrees: {}); confidence {:.2}",
            cap.version, so.main, so.agrees_on_main, r.confidence
        );
    }
    if !cap.available {
        eprintln!("skipped the comparison: no libbluray on this machine ({}): it did not run", cap.reason);
    }
}

/// The helper's additive calls (Go: `capabilities`, `ranking` with and without a second opinion,
/// `chapters`, a limit, `consistency`), asked in process.
#[test]
fn helper_ranking_calls() {
    let (dir, feature) = synth_folder(42);
    let d = open(dir.path()).expect("open");
    for second in [false, true] {
        let mut opt = RankOptions::default();
        if second {
            // A second opinion that agrees: the engine's own pick, as a reader of the disc.
            let alone = d.analyze(&RankOptions::default());
            opt.second_opinion =
                Some(crate::heuristics::SecondOpinion { source: "other reader 1.0".into(), main: alone.main, titles: Vec::new() });
        }
        let r = d.analyze(&opt);
        assert!(
            r.main == feature && !r.confidence_label.is_empty() && !r.why.is_empty(),
            "ranking: main {}, confidence {}, why {:?}",
            r.main,
            r.confidence_label,
            r.why
        );
        assert_eq!(r.candidates.len(), 15, "total");
        let first = &r.candidates[0];
        assert!(!first.evidence.is_empty() && first.flags.names().contains(&"main"), "first candidate: {first:?}");
        assert!(first.flags.has(Flag::MAIN));
        assert_eq!(r.second_opinion.is_some(), second);
    }
    let ch = d.playlists[&feature].chapters().expect("chapters");
    assert!(ch.len() >= 2 && ch[1].start == 600.0, "chapters: {ch:?}");
    assert!(d.analyze(&RankOptions::default()).candidates.iter().take(3).count() == 3);
    let _ = d.consistency(); // asked, and must not fail
}
