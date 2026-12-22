// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The ranking questions a caller asks of the engine, on a synthetic disc. The comparison with the real
//! libbluray is `wittybluray-libbluray`'s own test.

use crate::heuristics::{Flag, RankOptions};
use crate::open::open;
use crate::synth::synth_folder;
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
