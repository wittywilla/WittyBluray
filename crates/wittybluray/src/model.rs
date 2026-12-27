// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module says about a disc: its page, its ranking as kept, the film an administrator chose, and
//! whether a libbluray can be asked.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The longest name kept for a playlist or chapter, in characters.
pub const MAX_LABEL: usize = 200;

/// Names given to a disc's playlists and chapters, keyed by playlist number and chapter number (as text, for JSON).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Labels {
    /// Playlist number to name.
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    /// Playlist number to chapter number to name.
    #[serde(default)]
    pub chapters: BTreeMap<String, BTreeMap<String, String>>,
}

fn number(k: &str) -> bool {
    k.parse::<u32>().is_ok_and(|n| n < 100_000) && !k.starts_with('+')
}

fn clip(v: &str) -> String {
    v.trim().chars().take(MAX_LABEL).collect()
}

impl Labels {
    /// Drops empty names and names of nothing numbered, and trims and shortens the rest.
    pub fn clean(&self) -> Labels {
        let mut out = Labels::default();
        for (k, v) in &self.titles {
            let v = clip(v);
            if !v.is_empty() && number(k) {
                out.titles.insert(k.clone(), v);
            }
        }
        for (t, names) in &self.chapters {
            if !number(t) {
                continue;
            }
            for (k, v) in names {
                let v = clip(v);
                if !v.is_empty() && number(k) {
                    out.chapters.entry(t.clone()).or_default().insert(k.clone(), v);
                }
            }
        }
        out
    }

    /// Puts the names on a disc's page.
    pub fn apply(&self, p: &mut Page) {
        let one = |t: &mut Title| {
            t.label = self.titles.get(&t.ttn.to_string()).cloned().unwrap_or_default();
            let names = self.chapters.get(&t.ttn.to_string());
            for c in &mut t.chapters {
                c.label = names.and_then(|n| n.get(&c.n.to_string())).cloned().unwrap_or_default();
            }
        };
        if let Some(m) = p.main.as_mut() {
            one(m);
        }
        p.extras.iter_mut().for_each(one);
    }
}

/// A disc's page: the film, the other playlists worth watching, the menus to jump into.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// The film.
    pub main: Option<Title>,
    /// The other playlists worth watching.
    #[serde(default)]
    pub extras: Vec<Title>,
    /// The menus a viewer can jump into.
    #[serde(default)]
    pub menus: Vec<Menu>,
    /// How many playlists were left out as decoys or hidden, when that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<u32>,
}

/// One playlist of a Blu-ray.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Title {
    /// The playlist number.
    pub ttn: u32,
    /// The disc's own name for it; empty for none.
    #[serde(default)]
    pub disc_name: String,
    /// The name someone gave it; empty for none.
    #[serde(default)]
    pub label: String,
    /// How long it is.
    #[serde(default)]
    pub duration_sec: f64,
    /// Its chapters.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// Its sound tracks, by name.
    #[serde(default)]
    pub audio: Vec<String>,
    /// Its subtitles, by language.
    #[serde(default)]
    pub subtitles: Vec<String>,
    /// How many camera angles.
    #[serde(default)]
    pub angles: u32,
    /// Whether it is wide-screen (a Blu-ray always is).
    #[serde(default)]
    pub wide: bool,
}

/// One chapter of a playlist.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    /// Its number.
    pub n: u32,
    /// Where it starts, in seconds.
    #[serde(default)]
    pub start: f64,
    /// The name someone gave it.
    #[serde(default)]
    pub label: String,
}

/// One of the disc's menus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Menu {
    /// `title`: the disc's top menu.
    pub kind: String,
    /// Always 0 on a Blu-ray (a DVD's title set).
    #[serde(default)]
    pub vts: u32,
    /// What to call it.
    #[serde(default)]
    pub label: String,
}

/// The ranking of a disc, as kept and shown: which playlist is the film and why, with how sure the engine is;
/// other versions, a TV disc's episodes and the other candidates; and what was wrong with the copy. Lists are
/// cut to what a page shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rank {
    /// The module and version that gave it, such as `wittybluray 0.10.0`.
    #[serde(default)]
    pub engine: String,
    /// The engine's pick; left out when it found nothing that could be the film.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<u32>,
    /// How sure it is, 0 to 1.
    #[serde(default)]
    pub confidence: f64,
    /// high, medium or low.
    #[serde(default)]
    pub level: String,
    /// In one sentence, why.
    #[serde(default)]
    pub why: String,
    /// The reasons that follow.
    #[serde(default)]
    pub reasons: Vec<String>,
    /// What speaks against it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<String>,
    /// The next best candidate, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_up: Option<u32>,
    /// Other cuts of the film.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Version>,
    /// A TV disc's episodes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub episodes: Vec<Episode>,
    /// The playlist that plays every episode, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_all: Option<u32>,
    /// The playlists that were weighed, best first, without decoys.
    #[serde(default)]
    pub candidates: Vec<Candidate>,
    /// How many playlists are decoys.
    #[serde(default)]
    pub decoys: u32,
    /// How many candidates are not listed here.
    #[serde(default)]
    pub hidden: u32,
    /// What the engine says about the disc as a whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// What was read from a backup copy or mended (the first few).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<String>,
    /// How many such places there were in all.
    #[serde(default)]
    pub repair_count: u32,
    /// Where the copy's structures still disagree (the worst first, the first few).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<Issue>,
    /// How many such places there were in all.
    #[serde(default)]
    pub issue_count: u32,
    /// How many unreadable sectors were read as blank.
    #[serde(default)]
    pub padded_sectors: u64,
    /// How many reads were tried again.
    #[serde(default)]
    pub read_retries: u64,
    /// The video is encrypted: the structure was still read, nothing plays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected: bool,
    /// How another reader of the disc saw it, or why none did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_opinion: Option<SecondOpinion>,
    /// When it was worked out, seconds since 1970.
    #[serde(default)]
    pub at: i64,
}

/// Another way to see the film (a cut: `edition`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    /// `edition`, or `angle`.
    pub kind: String,
    /// Its playlist.
    pub ttn: u32,
    /// Its angle, when it is one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: u32,
    /// How long.
    #[serde(default)]
    pub duration_sec: f64,
    /// What to call it.
    #[serde(default)]
    pub label: String,
    /// Whether it is the one Play plays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub main: bool,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One episode of a TV disc, in viewing order. One that has no playlist of its own is a stretch of the play-all
/// playlist: `part` is then true, and it starts at `start_sec`, at play item `item`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    /// Its place in viewing order, from 1.
    pub index: u32,
    /// The last one it holds, when it is as long as two.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last: u32,
    /// Its playlist.
    pub ttn: u32,
    /// How long.
    #[serde(default)]
    pub duration_sec: f64,
    /// Where it starts in its playlist.
    #[serde(default)]
    pub start_sec: f64,
    /// The play item it starts at, when it is a part.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub item: u32,
    /// Whether it is part of a longer playlist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub part: bool,
}

impl Episode {
    /// What it is called: "Episode 3", or "Episodes 1 and 2".
    pub fn name(&self) -> String {
        witty_bluray::episode_name(self.index as i32, self.last as i32)
    }
}

/// A playlist as the engine scored it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The playlist.
    pub ttn: u32,
    /// How long.
    #[serde(default)]
    pub duration_sec: f64,
    /// How many chapters.
    #[serde(default)]
    pub chapters: u32,
    /// main, extra, part and so on.
    #[serde(default)]
    pub class: String,
    /// Its score.
    #[serde(default)]
    pub score: f64,
    /// A decoy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decoy: bool,
    /// Why it scored as it did (the first few).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

/// One place where a copy's structures disagree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// error, warn or info.
    pub severity: String,
    /// What kind of disagreement.
    pub kind: String,
    /// The playlist it is about; left out when it is about no one playlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttn: Option<u32>,
    /// In words.
    pub what: String,
}

/// How another reader (a libbluray) saw the same disc.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondOpinion {
    /// Who gave it.
    #[serde(default)]
    pub source: String,
    /// Whether it agrees on the film.
    #[serde(default)]
    pub agrees: bool,
    /// Its pick, if it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<u32>,
    /// Where it differs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub differences: Vec<String>,
    /// How many more differences there are than those listed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
    /// Why none was taken, when one was asked for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Whether a libbluray can be asked, as an administrator is told (`GET /libbluray` and the analysis).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondState {
    /// The setting `libbluray` is on.
    pub enabled: bool,
    /// A libbluray can be asked: the permission was granted, one is installed, and it loaded.
    pub available: bool,
    /// Its version.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Why not, when not available.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// The film an administrator chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    /// The playlist.
    pub ttn: u32,
    /// The account that chose.
    #[serde(default)]
    pub by: String,
    /// When, seconds since 1970.
    #[serde(default)]
    pub at: i64,
    /// The engine's pick when it was chosen, for going back to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<u32>,
}

/// What the engine says of a disc. Which playlist is the film is the module's to decide from this and the choice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscInfo {
    /// bluray.
    pub kind: String,
    /// The volume's name, or the item's title when it has none.
    #[serde(default)]
    pub label: String,
    /// How long the engine's pick plays; 0 when not known.
    #[serde(default)]
    pub runtime_sec: f64,
    /// The engine's pick, if it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_main: Option<u32>,
    /// The ranking, when there is one.
    pub rank: Option<Rank>,
    /// Encrypted: the engine refuses it.
    #[serde(default)]
    pub scrambled: bool,
    /// The ranking is still being worked out (never, in a module: it is worked out when asked).
    #[serde(default)]
    pub pending: bool,
    /// Why there is no ranking.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rank_error: String,
    /// The page, when asked for.
    pub page: Option<Page>,
    /// What the page is made of, so that an administrator's choice of film can lay it out again.
    #[serde(skip)]
    pub kit: Option<Arc<PageKit>>,
    /// Whether a libbluray can be asked, for an administrator's rows: filled in by the caller that needs it.
    #[serde(skip)]
    pub second: SecondState,
}

/// Everything a disc's page is made of, whichever playlist is the film.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageKit {
    /// The playlists a page may show, by number, with their chapters and streams.
    pub titles: BTreeMap<u32, Title>,
    /// The playlists worth watching besides the film, in the engine's order.
    pub listed: Vec<u32>,
    /// The playlists that can be made the film.
    pub chooseable: BTreeSet<u32>,
    /// The disc's menus.
    pub menus: Vec<Menu>,
    /// The engine's pick, if it made one.
    pub engine_main: Option<u32>,
    /// How many playlists are left out.
    pub hidden: u32,
}

impl PageKit {
    /// The page with `main` as the film: the film first (the engine's pick when `main` has no page of its own),
    /// the others worth watching longest first, and the disc's menus.
    pub fn page(&self, main: Option<u32>) -> Page {
        let film = main.and_then(|n| self.titles.get(&n)).or_else(|| self.engine_main.and_then(|n| self.titles.get(&n))).cloned();
        let at = film.as_ref().map(|t| t.ttn);
        let mut extras: Vec<Title> = self.listed.iter().filter(|n| Some(**n) != at).filter_map(|n| self.titles.get(n).cloned()).collect();
        // Longest first, which is also the order they are numbered in.
        extras.sort_by(|a, b| b.duration_sec.total_cmp(&a.duration_sec).then(a.ttn.cmp(&b.ttn)));
        Page { main: film, extras, menus: self.menus.clone(), hidden: Some(self.hidden) }
    }
}

impl DiscInfo {
    /// Lays the page out with `ttn` as the film, as an administrator chose.
    pub fn with_main(mut self, ttn: u32) -> Self {
        if let Some(k) = &self.kit {
            self.page = Some(k.page(Some(ttn)));
        }
        self
    }
}

/// Which playlist is the film and why (`GET /discs/{id}/analysis`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    /// bluray.
    pub kind: String,
    /// The engine gave a ranking; without one, the main playlist is the older rule's pick.
    pub ranked: bool,
    /// The ranking is still being worked out.
    pub pending: bool,
    /// What Play plays, if anything can be the film.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<u32>,
    /// The engine's own pick, if it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_main: Option<u32>,
    /// The administrator's choice, or null.
    pub chosen: Option<Choice>,
    /// "admin" when an administrator chose, told to administrators only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chosen_by: String,
    /// The ranking, or null.
    pub rank: Option<Rank>,
    /// Whether this person may choose.
    pub can_choose: bool,
    /// Why there is no ranking.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rank_error: String,
    /// An encrypted disc.
    pub protected: bool,
    /// Whether a libbluray can be asked for a second opinion: told to administrators only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_opinion: Option<SecondState>,
}
