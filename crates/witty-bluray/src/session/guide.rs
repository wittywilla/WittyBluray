// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a player can show about the engine's ranking of a disc, and the choices it can offer besides
//! what the disc's own menus lead to. WittyDVD's player answers the same two calls with the same shape,
//! so a window draws one chooser for both: `guide()` and `choose(id)`.

use serde::{Deserialize, Serialize};
use witty_disc_session::{CODE_MISSING, Presentation, RefusalError};

use super::BluraySession;
use crate::heuristics::*;

/// Limits on what a guide lists. A disc with a thousand playlists isn't a menu.
pub const MAX_OTHERS: usize = 24;
const MAX_EPISODES: usize = 64;
const MAX_VERSIONS: usize = 16;
const MAX_NOTES: usize = 8;
const MAX_REPAIRS: usize = 12;

fn is_zero_i(n: &i64) -> bool {
    *n == 0
}
fn is_zero_f(n: &f64) -> bool {
    *n == 0.0
}
fn is_zero_i32(n: &i32) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_empty<T>(v: &[T]) -> bool {
    v.is_empty()
}
fn is_blank(s: &str) -> bool {
    s.is_empty()
}
fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}

/// The engine's reading of a disc, in a form for a window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    /// `bluray`.
    pub kind: String,
    /// What the engine picked as the film, none when no playlist can be it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<Choice>,
    /// One sentence on why that pick.
    #[serde(default, skip_serializing_if = "is_blank")]
    pub why: String,
    /// The engine's own reasons for the pick and for how sure it is, the weightiest first.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub reasons: Vec<String>,
    /// How sure the pick is, from 0 to 1.
    pub confidence: f64,
    /// The same as high, medium or low.
    pub level: String,
    /// The cuts of a film that has several (theatrical and extended), the picked one included,
    /// longest first.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub versions: Vec<Choice>,
    /// A TV disc's episodes in viewing order. A disc with only a play-all playlist has its parts here
    /// instead, each starting inside that playlist.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub episodes: Vec<Choice>,
    /// The playlist that plays the episodes one after another.
    #[serde(rename = "playAll", default, skip_serializing_if = "Option::is_none")]
    pub play_all: Option<Choice>,
    /// The playlists a viewer might want instead, best first. Decoys are left out.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub others: Vec<Choice>,
    /// How many decoys there are.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub decoys: i32,
    /// How many playlists are not listed.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub hidden: i32,
    /// The engine's notes for people.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub warnings: Vec<String>,
    /// Where the disc's playlists, clip information and stream files disagree, the most serious first.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub repairs: Vec<String>,
    /// How many such places there are in all.
    #[serde(rename = "repairCount", default, skip_serializing_if = "is_zero_i32")]
    pub repair_count: i32,
    /// Part of the shape WittyDVD's player shares. This engine reads structure only and pads nothing,
    /// so it stays 0.
    #[serde(rename = "paddedSectors", default, skip_serializing_if = "is_zero_i64")]
    pub padded_sectors: i64,
    /// Part of the shape WittyDVD's player shares; stays 0.
    #[serde(rename = "readRetries", default, skip_serializing_if = "is_zero_i64")]
    pub read_retries: i64,
}

/// One thing a viewer can ask for by its id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// What `choose` takes.
    pub id: String,
    /// `feature`, `version`, `episode`, `playAll` or `title`.
    pub kind: String,
    /// Its name.
    pub label: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "is_blank")]
    pub detail: String,
    /// The playlist that plays it.
    pub title: i64,
    /// Several playlists, where that applies.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub titles: Vec<i64>,
    /// Its length in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// Its chapters.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub chapters: i64,
    /// Where it begins inside `title`: a part of a play-all playlist.
    #[serde(rename = "startSec", default, skip_serializing_if = "is_zero_f")]
    pub start_sec: f64,
    /// The chapter it begins at.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub chapter: i64,
    /// Belongs to WittyDVD's versions; unused here.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub angle: i64,
    /// Belongs to WittyDVD's versions; unused here.
    #[serde(rename = "parentalLevel", default, skip_serializing_if = "is_zero_i")]
    pub parental_level: i64,
    /// The version that is the feature as picked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub main: bool,
    /// Where the choice came from.
    #[serde(default, skip_serializing_if = "is_blank")]
    pub source: String,
    /// It is one stream.
    #[serde(rename = "oneStream", default, skip_serializing_if = "is_false")]
    pub one_stream: bool,
    /// The play item a part starts at.
    #[serde(skip)]
    item: usize,
}

fn clock(sec: f64) -> String {
    let n = (sec + 0.5) as i64;
    format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
}

/// Says a playlist's class in words for a menu.
fn class_words(class: &str) -> &'static str {
    match class {
        CLASS_PLAY_ALL => "plays all the episodes",
        CLASS_EPISODE => "episode",
        CLASS_DUPLICATE => "the same as another playlist",
        CLASS_ALTERNATE => "another cut of the feature",
        CLASS_INTRO => "intro",
        CLASS_STUB => "a few seconds",
        CLASS_TRAILER => "trailer",
        CLASS_FEATURETTE => "featurette",
        CLASS_EXTRA => "extra",
        _ => "",
    }
}

/// Says in one sentence why a playlist was picked, from what the engine noted about it.
fn why_line(c: &Candidate) -> String {
    let mut parts: Vec<String> = Vec::new();
    if c.flags.has(Flag::FIRST_PLAY) {
        parts.push("the disc starts it by itself".into());
    } else if c.flags.has(Flag::TITLE_ONE) {
        parts.push("the disc's first title plays it".into());
    } else if c.flags.has(Flag::MENU_TARGET) {
        parts.push("one of the disc's titles plays it".into());
    } else if c.flags.has(Flag::BDJ_TARGET) {
        parts.push("the disc's Java program names it".into());
    }
    parts.push(format!("it has {} of video of its own", clock(c.distinct)));
    if c.cluster_size > 1 {
        parts.push(format!("of {} playlists with the same clips it is the one in playing order", c.cluster_size));
    }
    format!("Playlist {:05} is the main feature because {}.", c.playlist_num, parts.join(", "))
}

impl BluraySession {
    /// The engine's ranking of the disc in a form for a window. It is built once.
    pub fn guide(&mut self) -> Guide {
        if self.guide.is_none() {
            let g = self.build_guide();
            self.guide = Some(g);
        }
        self.guide.clone().unwrap_or_default()
    }

    fn build_guide(&mut self) -> Guide {
        let r = self.rank();
        let mut g = Guide { kind: "bluray".into(), confidence: r.confidence, level: r.confidence_label.clone(), ..Guide::default() };
        if g.level.is_empty() {
            g.level = "low".into();
        }
        if r.main >= 0
            && let Some(main) = r.candidate(r.main)
        {
            g.feature = Some(Choice {
                id: "feature".into(),
                kind: "feature".into(),
                label: format!("Playlist {:05}", main.playlist_num),
                detail: main.video.clone(),
                title: i64::from(main.playlist_num),
                duration: main.duration,
                chapters: r.chapters.len() as i64,
                ..Choice::default()
            });
            g.why = why_line(main);
        }
        g.reasons = r.why.iter().take(MAX_NOTES).cloned().collect();
        for e in r.editions.iter().take(MAX_VERSIONS) {
            let mut label = e.label.clone();
            if let Some(f) = label.get(..1) {
                label = format!("{}{}", f.to_uppercase(), &label[1..]);
            }
            let mut c = Choice {
                id: format!("edition:{}", e.playlist),
                kind: "version".into(),
                label,
                detail: format!("playlist {:05}", e.playlist),
                title: i64::from(e.playlist),
                duration: e.duration,
                chapters: i64::from(e.chapters),
                main: e.main,
                ..Choice::default()
            };
            if e.own >= 1.0 {
                c.detail += &format!(", {} only in this cut", clock(e.own));
            }
            g.versions.push(c);
        }
        for e in r.episodes.iter().take(MAX_EPISODES) {
            g.episodes.push(Choice {
                id: format!("episode:{}", e.index),
                kind: "episode".into(),
                label: format!("Episode {}", e.index),
                detail: format!("playlist {:05}", e.playlist),
                title: i64::from(e.playlist),
                duration: e.duration,
                chapters: i64::from(e.chapters),
                ..Choice::default()
            });
        }
        // Parts of a play-all playlist with no playlists for its episodes are the engine's guess at
        // where the episodes begin, and say so.
        let whole = if r.play_all < 0 { r.main } else { r.play_all };
        if r.episodes.is_empty() && whole >= 0 {
            for p in &r.play_all_parts {
                if g.episodes.len() >= MAX_EPISODES {
                    break;
                }
                g.episodes.push(Choice {
                    id: format!("part:{}", p.index),
                    kind: "episode".into(),
                    label: format!("Part {}", p.index),
                    detail: format!("in playlist {whole:05}, from {}", clock(p.start)),
                    title: i64::from(whole),
                    duration: p.duration,
                    start_sec: p.start,
                    item: usize::try_from(p.first_item).unwrap_or(0),
                    ..Choice::default()
                });
            }
        }
        if r.play_all >= 0
            && let Some(c) = r.candidate(r.play_all)
        {
            g.play_all = Some(Choice {
                id: "playall".into(),
                kind: "playAll".into(),
                label: "Play all".into(),
                detail: format!("playlist {:05}", c.playlist_num),
                title: i64::from(c.playlist_num),
                duration: c.duration,
                chapters: i64::from(c.chapters),
                ..Choice::default()
            });
        }
        g.decoys = r.decoys.len() as i32;
        for c in &r.candidates {
            if c.playlist_num == r.main {
                continue;
            }
            if c.class == CLASS_DECOY || g.others.len() >= MAX_OTHERS {
                g.hidden += 1;
                continue;
            }
            let detail = if c.class == CLASS_MAIN { "" } else { class_words(&c.class) };
            g.others.push(Choice {
                id: format!("title:{}", c.playlist_num),
                kind: "title".into(),
                label: format!("Playlist {:05}", c.playlist_num),
                detail: detail.into(),
                title: i64::from(c.playlist_num),
                duration: c.duration,
                chapters: i64::from(c.chapters),
                ..Choice::default()
            });
        }
        g.warnings = r.warnings.iter().take(MAX_NOTES).cloned().collect();
        // What can't play as written, and what plays otherwise than the disc says. The oddities that
        // change nothing are left to the engine's own diagnosis.
        for inc in self.disc.consistency() {
            if inc.severity == "info" {
                continue;
            }
            g.repair_count += 1;
            if g.repairs.len() < MAX_REPAIRS {
                g.repairs.push(inc.what.clone());
            }
        }
        g
    }

    /// Plays one of the guide's choices.
    pub fn choose(&mut self, id: &str) -> Result<Presentation, RefusalError> {
        let g = self.guide();
        let missing = || RefusalError::new(CODE_MISSING, "This disc has no such choice.");
        let mut found: Option<&Choice> = None;
        for c in g.feature.iter().chain(g.play_all.iter()).chain(&g.versions).chain(&g.episodes).chain(&g.others) {
            if c.id == id {
                found = Some(c);
            }
        }
        let c = found.ok_or_else(missing)?;
        let pl = i32::try_from(c.title).ok().and_then(|n| self.disc.playlist(n)).cloned().ok_or_else(missing)?;
        if c.start_sec > 0.0 && c.item < pl.items.len() {
            // A part of a play-all playlist begins with one of its play items.
            let t = pl.items[c.item].in_;
            return Ok(self.play(&pl, c.item, t));
        }
        Ok(self.play(&pl, 0, 0))
    }
}
