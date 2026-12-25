// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What each playlist of a disc is to a person: its class, whether it is a bonus feature, and the disc's own name
//! for it. The one place that decides it: the session's `info`, the `disc.playback` feature and the module's page read it.

use crate::heuristics::{CLASS_ALTERNATE, CLASS_DECOY, CLASS_MENU, CLASS_STUB, Candidate, Ranking};
use crate::mpls::Playlist;
use crate::open::Disc;
use std::collections::{BTreeMap, BTreeSet};
use witty_disc_session::{AudioTrack, SubtitleTrack, TitleInfo, is_bonus, number_titles};

pub use witty_disc_session::BONUS_MIN_SEC;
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
    let offered = |class: &str| is_bonus(class, secs);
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

/// The titles to tell of: the film, the bonus features and whatever else runs a minute or more, by number.
pub fn titles(d: &Disc, r: &Ranking) -> Vec<TitleInfo> {
    let episodes: BTreeMap<i32, i32> = r.episodes.iter().map(|e| (e.playlist, e.index)).collect();
    let mut out = Vec::new();
    for (n, f) in facts(d, r) {
        let Some(pl) = d.playlist(n) else { continue };
        let main = r.main == Some(n);
        let duration = d.playlist_duration(pl);
        // Very short playlists are logos and menu backgrounds, not titles.
        if !(duration >= 60.0 || main || f.bonus) {
            continue;
        }
        let mut t = TitleInfo {
            n: i64::from(n),
            duration,
            chapters: pl.chapters().map_or(0, |c| c.len() as i64),
            main,
            class: f.class,
            bonus: f.bonus,
            ..TitleInfo::default()
        };
        if let Some(name) = f.disc_name {
            (t.name, t.name_from) = (name, "disc".into());
        } else if let Some(index) = episodes.get(&n) {
            t.name = format!("Episode {index}");
        }
        if let Some(it) = pl.items.first() {
            t.audio = it
                .audio
                .iter()
                .map(|a| AudioTrack {
                    language: a.lang.clone(),
                    codec: a.coding_name(),
                    // The tables say mono or stereo; "multi-channel" gives no count.
                    channels: match a.format {
                        1 => 1,
                        3 => 2,
                        _ => 0,
                    },
                })
                .collect();
            t.subtitles = it.pg.iter().map(|s| SubtitleTrack { language: s.lang.clone() }).collect();
        }
        out.push(t);
    }
    number_titles("bluray", &mut out);
    out
}
