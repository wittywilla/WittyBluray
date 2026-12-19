// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The cross-check with a libbluray the user has installed, on real files: a synthetic disc as a
//! folder and as a UDF image, skipped on a machine without one; and the ranking questions a caller
//! asks of the engine, on the same disc.

use crate::heuristics::{Flag, RankOptions};
use crate::open::open;
use crate::synth::synth_folder;
#[cfg(feature = "libbluray")]
use crate::synth::synth_image;

#[cfg(feature = "libbluray")]
use crate::libbluray;

/// The libbluray installed on this machine, if any (`synth::installed_libbluray`).
#[cfg(feature = "libbluray")]
fn installed_libbluray() -> Option<std::sync::Arc<dyn libbluray::Lib>> {
    let path = crate::synth::installed_libbluray()?;
    let near = crate::synth::decryption_libraries_near(&path);
    assert!(near.is_empty(), "the libbluray tested against must have no decryption library it could load: {near:?}");
    Some(libbluray::load_path(path.to_str()?).unwrap_or_else(|e| panic!("{path:?} is installed but doesn't load: {e}")))
}

#[cfg(feature = "libbluray")]
#[test]
fn cross_check_with_installed_libbluray() {
    let Some(lib) = installed_libbluray() else {
        eprintln!("skipped the comparison: no libbluray in the usual places on this machine");
        return;
    };
    let cap = libbluray::capability(lib.as_ref());
    let (dir, feature) = synth_folder(41);
    let (_idir, img, _) = synth_image(41);
    for path in [dir.path().to_path_buf(), img] {
        let d = open(&path).expect("open");
        let (r, note) = libbluray::analyze(lib.as_ref(), &d, RankOptions::default());
        assert_eq!(r.main, Some(feature), "{path:?}: main {:05}, want {feature:05}", crate::tests::Pl(r.main));
        // With the library: it must have been asked, on the folder and on the UDF image, and every
        // playlist it lists must agree with this engine on length, chapters, chapter times and angles.
        // It may pick the feature or keep playlists by its own rules ("main", "present").
        let loaded = crate::synth::decryption_libraries_loaded();
        assert!(loaded.is_empty(), "a decryption library was loaded: {loaded:?}");
        let so = r.second_opinion.as_ref().unwrap_or_else(|| panic!("{path:?}: libbluray {} was not asked: {note}", cap.version));
        assert!(note.is_empty(), "{path:?}: libbluray {} was not asked: {note}", cap.version);
        for x in &so.disagreements {
            assert!(matches!(x.field.as_str(), "main" | "present"), "{path:?}: libbluray {} disagrees: {x:?}", cap.version);
        }
        eprintln!(
            "{path:?}: libbluray {} picks {:05} (agrees: {}); confidence {:.2}",
            cap.version,
            crate::tests::Pl(so.main),
            so.agrees_on_main,
            r.confidence
        );
    }
}

/// The engine's answers a caller builds on: the ranking with and without a second opinion, the
/// chapters, a limit, and the consistency of the copy.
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
            r.main == Some(feature) && !r.confidence_label.is_empty() && !r.why.is_empty(),
            "ranking: main {}, confidence {}, why {:?}",
            crate::tests::Pl(r.main),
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
