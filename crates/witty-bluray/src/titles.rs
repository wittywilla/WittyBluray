// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What each playlist of a disc is to a person: its class, whether it is a bonus feature, and the disc's own name
//! for it. The one place that decides it; the module's page reads it.

use crate::heuristics::{CLASS_ALTERNATE, CLASS_DECOY, CLASS_MENU, CLASS_STUB, Candidate, Ranking};
use crate::mpls::Playlist;
use crate::open::Disc;
use std::collections::{BTreeMap, BTreeSet};

/// Anything shorter is never offered as a bonus feature.
pub const BONUS_MIN_SEC: f64 = 15.0;
/// A playlist with menu graphics over less than this is a menu's background.
const MENU_UNDER_SEC: f64 = 600.0;

/// One playlist, classed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The ranking's class, with a menu's background and another cut of the film said so.
    pub class: String,
    /// An extra a person should be offered: not the film, a play-all, an episode, a menu, a decoy, a duplicate,
    /// another cut or a few seconds of video.
    pub bonus: bool,
    /// The name the disc's own metadata gives it.
    pub disc_name: Option<String>,
}

/// The names the disc's own metadata gives to playlists: a title's name, where its program leads to one playlist.
fn disc_names(d: &Disc) -> BTreeMap<i32, String> {
    let mut out = BTreeMap::new();
    let Some(meta) = d.meta() else { return out };
    // Reading where a title leads costs something: a real disc names a few dozen at most.
    for (&title, name) in meta.titles.iter().take(100) {
        let name = name.trim();
        let Ok(title) = usize::try_from(title) else { continue };
        if name.is_empty() {
            continue;
        }
        let mut leads: Vec<i32> = d
            .title_reach(title)
            .playlists
            .into_iter()
            .filter(|n| d.playlist(*n).is_some_and(|pl| d.playlist_duration(pl) >= BONUS_MIN_SEC))
            .collect();
        leads.dedup();
        if let [only] = leads[..] {
            out.entry(only).or_insert_with(|| name.to_owned());
        }
    }
    out
}

fn class_of(d: &Disc, pl: &Playlist, c: Option<&Candidate>, decoy: bool, edition: bool) -> (String, bool) {
    let secs = d.playlist_duration(pl);
    let offered = |class: &str| matches!(class, "intro" | "trailer" | "featurette" | "extra") && secs >= BONUS_MIN_SEC;
    let mut class = c.map_or(CLASS_STUB, |c| c.class.as_str());
    let first = pl.items.first();
    if decoy {
        class = CLASS_DECOY;
    } else if edition && offered(class) {
        class = CLASS_ALTERNATE;
    } else if first.is_some_and(|it| !it.ig.is_empty()) && secs < MENU_UNDER_SEC && offered(class) {
        class = CLASS_MENU;
    }
    let bonus = first.is_some_and(|it| !it.video.is_empty()) && offered(class);
    (class.to_owned(), bonus)
}

/// Every playlist of the disc, by number.
pub fn facts(d: &Disc, r: &Ranking) -> BTreeMap<i32, Facts> {
    let by_num: BTreeMap<i32, &Candidate> = r.candidates.iter().map(|c| (c.playlist_num, c)).collect();
    let decoys: BTreeSet<i32> = r.decoys.iter().copied().collect();
    let editions: BTreeSet<i32> = r.editions.iter().filter(|e| !e.main).map(|e| e.playlist).collect();
    let mut names = disc_names(d);
    d.playlists
        .iter()
        .map(|(n, pl)| {
            let (class, bonus) = class_of(d, pl, by_num.get(n).copied(), decoys.contains(n), editions.contains(n));
            (*n, Facts { class, bonus, disc_name: names.remove(n) })
        })
        .collect()
}
