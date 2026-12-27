// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Playlist ranking heuristics: which playlist is the feature, which are episodes, decoys or
//! extras. Everything here works from the unencrypted navigation and metadata of the disc: the
//! playlists (MPLS), the clip information (CLPI), index.bdmv, a static reading of
//! MovieObject.bdmv, the presence of BD-J objects and the sizes of the .m2ts files. Nothing is
//! decrypted and nothing here reads, derives or guesses AACS or BD+ keys: an encrypted disc is
//! still refused elsewhere, whatever these scores say.
//!
//! The shape of the API mirrors the DVD engine's title ranking (`rank_playlists`, `analyze`,
//! `explain`, `episodes`, `DEFAULT_WEIGHTS`) so a server can treat both kinds of disc alike.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::bytes::ticks45;
use crate::chapters::Chapter;
use crate::clpi::Clip;
use crate::consistency::{ClipState, clip_file_state, clip_start, fmt_dur, size_text};
use crate::episodes::{classify, detect_editions, detect_episodes, split_play_all};
use crate::index::ObjectKind;
use crate::mobj_static::{MAX_ABS_WORK, Reach, ReachStart};
use crate::mpls::{PlayItem, Playlist};
use crate::open::Disc;

// ------------------------------------------------------------------------------------ hashing

/// A small multiplicative hasher for the integer keys of the ranking: the standard one is built
/// to resist attackers and costs several times more on the tens of thousands of segments a disc
/// with obfuscated playlists has.
#[derive(Default, Clone, Copy)]
pub(crate) struct Fx(u64);

const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;

impl Fx {
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(FX_SEED);
    }
}

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.add(u64::from(*b));
        }
    }

    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) type FxBuild = BuildHasherDefault<Fx>;
pub(crate) type FxSet<T> = std::collections::HashSet<T, FxBuild>;
pub(crate) type FxMap<K, V> = HashMap<K, V, FxBuild>;

// ------------------------------------------------------------------------------------- flags

/// What the engine found out about a playlist: a set of the `Flag::*` constants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Flag(pub u32);

impl Flag {
    /// The engine's pick.
    pub const MAIN: Flag = Flag(1 << 0);
    /// Structure-protection decoy or junk.
    pub const DECOY: Flag = Flag(1 << 1);
    /// A title's HDMV program plays it, or a BD-J object lists it.
    pub const MENU_TARGET: Flag = Flag(1 << 2);
    /// First play reaches this long playlist (static reading).
    pub const FIRST_PLAY: Flag = Flag(1 << 3);
    /// Title 1 reaches this long playlist (static reading).
    pub const TITLE_ONE: Flag = Flag(1 << 4);
    /// A short playlist first play passes on its way.
    pub const INTRO: Flag = Flag(1 << 5);
    /// One episode of a TV disc.
    pub const EPISODE: Flag = Flag(1 << 6);
    /// Plays the episodes one after another.
    pub const PLAY_ALL: Flag = Flag(1 << 7);
    /// The same segments in the same order as a lower-numbered playlist.
    pub const DUPLICATE: Flag = Flag(1 << 8);
    /// Another playlist's segments in a less natural order.
    pub const SHUFFLED: Flag = Flag(1 << 9);
    /// In or out times outside the clip's time base.
    pub const OUT_OF_RANGE: Flag = Flag(1 << 10);
    /// Replays the same segments.
    pub const REPEATS: Flag = Flag(1 << 11);
    /// Many play items under a second or a few seconds long.
    pub const SEGMENT_SPAM: Flag = Flag(1 << 12);
    /// Names a clip whose .clpi or .m2ts is missing.
    pub const MISSING_CLIP: Flag = Flag(1 << 13);
    /// Names a clip whose .m2ts is empty.
    pub const ZERO_SIZE: Flag = Flag(1 << 14);
    /// Chapter marks name play items that don't exist.
    pub const BAD_CHAPTERS: Flag = Flag(1 << 15);
    /// Mostly the main playlist's video (another cut).
    pub const ALTERNATE: Flag = Flag(1 << 16);
    /// Has a 3D (MVC) dependent view.
    pub const STEREO_3D: Flag = Flag(1 << 17);
    /// Has a multi-angle play item.
    pub const MULTI_ANGLE: Flag = Flag(1 << 18);
    /// No video stream: a music disc's playlist.
    pub const AUDIO_ONLY: Flag = Flag(1 << 19);
    /// Names a clip whose .m2ts is much shorter than its information says.
    pub const TRUNCATED: Flag = Flag(1 << 20);
    /// One of several playlists of the same video that nothing tells apart.
    pub const AMBIGUOUS: Flag = Flag(1 << 21);
    /// One cut of a film that has several (seamless branching).
    pub const EDITION: Flag = Flag(1 << 22);
    /// The disc's Java program names it (static reading of its JAR files).
    pub const BDJ_TARGET: Flag = Flag(1 << 23);
    /// 2160p video.
    pub const UHD: Flag = Flag(1 << 24);
    /// HDR10, HDR10+ or Dolby Vision video.
    pub const HDR: Flag = Flag(1 << 25);
    /// A menu's background: menu graphics over a short loop.
    pub const MENU: Flag = Flag(1 << 26);

    /// Whether every flag in `g` is set.
    pub const fn has(self, g: Flag) -> bool {
        self.0 & g.0 == g.0
    }

    /// Whether any flag in `mask` is set.
    pub const fn any(self, mask: Flag) -> bool {
        self.0 & mask.0 != 0
    }

    /// Lists the flags set, in a fixed order.
    pub fn names(self) -> Vec<&'static str> {
        FLAG_NAMES.iter().enumerate().filter(|(i, _)| self.0 & (1 << i) != 0).map(|(_, n)| *n).collect()
    }
}

const FLAG_NAMES: [&str; 27] = [
    "main",
    "decoy",
    "menuTarget",
    "firstPlay",
    "titleOne",
    "intro",
    "episode",
    "playAll",
    "duplicate",
    "shuffled",
    "outOfRange",
    "repeats",
    "segmentSpam",
    "missingClip",
    "zeroSize",
    "badChapters",
    "alternate",
    "stereo3D",
    "multiAngle",
    "audioOnly",
    "truncated",
    "ambiguous",
    "edition",
    "bdjTarget",
    "uhd",
    "hdr",
    "menu",
];

impl BitOr for Flag {
    type Output = Flag;
    fn bitor(self, o: Flag) -> Flag {
        Flag(self.0 | o.0)
    }
}

impl BitOrAssign for Flag {
    fn bitor_assign(&mut self, o: Flag) {
        self.0 |= o.0;
    }
}

impl BitAnd for Flag {
    type Output = Flag;
    fn bitand(self, o: Flag) -> Flag {
        Flag(self.0 & o.0)
    }
}

impl fmt::Display for Flag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.names().join(","))
    }
}

/// The flags are written as a list of names.
impl Serialize for Flag {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.names().serialize(s)
    }
}

/// Reads a list of flag names; unknown names are ignored.
impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let names = Vec::<String>::deserialize(d)?;
        let mut f = Flag(0);
        for n in &names {
            if let Some(i) = FLAG_NAMES.iter().position(|k| k == n) {
                f.0 |= 1 << i;
            }
        }
        Ok(f)
    }
}

// ------------------------------------------------------------------------------------ classes

/// The main playlist.
pub const CLASS_MAIN: &str = "main";
/// A playlist that plays the episodes one after another.
pub const CLASS_PLAY_ALL: &str = "playAll";
/// One episode.
pub const CLASS_EPISODE: &str = "episode";
/// A decoy.
pub const CLASS_DECOY: &str = "decoy";
/// The same segments in the same order as another playlist.
pub const CLASS_DUPLICATE: &str = "duplicate";
/// Another cut of the main film.
pub const CLASS_ALTERNATE: &str = "alternate";
/// A short playlist first play passes through.
pub const CLASS_INTRO: &str = "intro";
/// A few seconds of video.
pub const CLASS_STUB: &str = "stub";
/// A trailer.
pub const CLASS_TRAILER: &str = "trailer";
/// A featurette.
pub const CLASS_FEATURETTE: &str = "featurette";
/// Something longer than a featurette that is not the film.
pub const CLASS_EXTRA: &str = "extra";
/// What plays behind a menu. It has a menu graphics stream and little video of its own, and often
/// plays one short clip over and over.
pub const CLASS_MENU: &str = "menu";

// ----------------------------------------------------------------------------------- the answer

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_empty<T>(v: &[T]) -> bool {
    v.is_empty()
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}

fn is_blank(s: &str) -> bool {
    s.is_empty()
}

/// One playlist as the engine scored it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The playlist's number.
    #[serde(rename = "playlist")]
    pub playlist_num: i32,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// Each readable segment counted once.
    #[serde(rename = "distinctSec")]
    pub distinct: f64,
    /// Its chapters.
    pub chapters: i32,
    /// Its play items.
    pub items: i32,
    /// Distinct clips named.
    pub clips: i32,
    /// The distinct clips' .m2ts bytes.
    #[serde(rename = "sizeBytes")]
    pub size: i64,
    /// Audio streams.
    #[serde(rename = "audioStreams")]
    pub audio: i32,
    /// PG streams.
    #[serde(rename = "subtitleStreams")]
    pub subtitles: i32,
    /// The audio streams' languages.
    #[serde(rename = "audioLanguages", default, skip_serializing_if = "is_empty")]
    pub languages: Vec<String>,
    /// The most angles of any play item.
    pub angles: i32,
    /// Its score.
    pub score: f64,
    /// Its class (`CLASS_*`).
    pub class: String,
    /// What was found out about it.
    pub flags: Flag,
    /// Why, in sentences.
    pub reasons: Vec<String>,
    /// `reasons` in a form a program can use: one entry per signal with its name, the points it
    /// gave or took, and the sentence.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub evidence: Vec<Evidence>,
    /// Describes the main video stream: "1080p H.264", "2160p HEVC HDR10", "1080p H.264 3D".
    #[serde(default, skip_serializing_if = "is_blank")]
    pub video: String,
    /// The PG streams' languages.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub subtitle_languages: Vec<String>,
    /// How well the play items follow on from each other, from -1 (every join goes back) to 1
    /// (every join continues in time): the evidence that tells a film from a shuffled copy of it.
    /// 1 for a single item.
    pub continuity: f64,
    /// Groups playlists that play the same set of segments (decoys are permutations and copies of
    /// one another): the lowest playlist number in the group.
    pub cluster: i32,
    /// How many are in the group; 1 for a playlist like no other.
    pub cluster_size: i32,

    #[serde(skip)]
    pub(crate) pl: Option<Arc<Playlist>>,
}

/// One signal's contribution to a candidate's score.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    /// distinct, continuity, backJumps, firstPlay, shuffled, ...
    pub signal: String,
    /// The points it gave or took.
    pub points: f64,
    /// The sentence.
    pub detail: String,
}

impl Candidate {
    /// The playlist the candidate was scored from.
    pub fn playlist(&self) -> Option<&Arc<Playlist>> {
        self.pl.as_ref()
    }

    /// Records one signal: its points, its flag, and its sentence, both as a reason for people
    /// and as evidence for programs.
    pub(crate) fn note(&mut self, signal: &str, points: f64, flag: Flag, detail: String) {
        let points = if points.is_finite() { points } else { 0.0 };
        self.score += points;
        self.flags |= flag;
        let msg = if points != 0.0 { format!("{points:+.1} {detail}") } else { detail.clone() };
        self.reasons.push(msg);
        let signal = if signal.is_empty() { "note" } else { signal };
        self.evidence.push(Evidence { signal: signal.to_string(), points: round1(points), detail });
    }
}

/// One episode of a TV disc, in viewing order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    /// 1-based viewing order.
    pub index: i32,
    /// The last one it holds: `index` itself, but for a long one that is two.
    #[serde(default)]
    pub last: i32,
    /// Its playlist.
    pub playlist: i32,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// Its chapters.
    pub chapters: i32,
}

impl Episode {
    /// What it is called: "Episode 3", or "Episodes 1 and 2".
    pub fn name(&self) -> String {
        episode_name(self.index, self.last)
    }
}

/// What an episode is called that holds those from `index` to `last`.
pub fn episode_name(index: i32, last: i32) -> String {
    if last > index { format!("Episodes {index} and {last}") } else { format!("Episode {index}") }
}

/// The engine's full answer for a disc. Playlist numbers start at 0 (00000.mpls is a real
/// playlist); one that isn't there is `None`, and left out of JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ranking {
    /// The pick first, then best first.
    pub candidates: Vec<Candidate>,
    /// The feature; `None` when no playlist can be it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<i32>,
    /// The playlist that plays every episode, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_all: Option<i32>,
    /// The episodes of a TV disc, in viewing order.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub episodes: Vec<Episode>,
    /// The decoys' numbers.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub decoys: Vec<i32>,
    /// The long playlist first play reaches, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_play: Option<i32>,
    /// The long playlist title 1 reaches, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_one: Option<i32>,
    /// The disc's first play or title 1 is a Java program, which this engine doesn't run; the
    /// ranking falls back to structure, helped by a static reading of the program's constants.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bdj: bool,
    /// Things worth telling the viewer.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub warnings: Vec<String>,
    /// How sure the pick is, from 0 to 1.
    pub confidence: f64,
    /// The same as "high", "medium" or "low".
    pub confidence_label: String,
    /// The reasons for the pick and for the confidence in short sentences, the weightiest first:
    /// what a server shows as "why this playlist".
    #[serde(default, skip_serializing_if = "is_empty")]
    pub why: Vec<String>,
    /// The cuts of a film that shares its video between several playlists (seamless branching:
    /// theatrical and extended), the main one included, longest first. Empty when there is one
    /// cut.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub editions: Vec<Edition>,
    /// The groups of playlists that play the same segments: the decoys of an obfuscated disc
    /// show as a few large ones.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub clusters: Vec<Cluster>,
    /// Splits a play-all playlist where its episodes begin. With per-episode playlists these are
    /// the `episodes` mapped onto it; without, they are a guess from play items of even length,
    /// and `episodes` stays empty.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub play_all_parts: Vec<Part>,
    /// The main playlist's chapters, mapped onto its playing time.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub chapters: Vec<Chapter>,
    /// The main playlist's video is 3D.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stereo3d: bool,
    /// The main playlist's video is 2160p.
    #[serde(default, skip_serializing_if = "is_false")]
    pub uhd: bool,
    /// "", "HDR10", "HDR10+" or "Dolby Vision".
    #[serde(default, skip_serializing_if = "is_blank")]
    pub hdr: String,
    /// The copy has no disc program at all.
    #[serde(default, skip_serializing_if = "is_false")]
    pub movie_only: bool,
    /// How the disc's own program was read for this ranking.
    pub program: ProgramReading,
    /// Counts the disagreements between playlists, clip information and stream files by kind
    /// (see `Disc::consistency`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inconsistencies: BTreeMap<String, i32>,
    /// The comparison with another reader of the disc (libbluray, when the user has it installed
    /// and the caller passed its answer in). `None` when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_opinion: Option<SecondOpinionReport>,
}

impl Default for Ranking {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            main: None,
            play_all: None,
            episodes: Vec::new(),
            decoys: Vec::new(),
            first_play: None,
            title_one: None,
            bdj: false,
            warnings: Vec::new(),
            confidence: 0.0,
            confidence_label: "low".into(),
            why: Vec::new(),
            editions: Vec::new(),
            clusters: Vec::new(),
            play_all_parts: Vec::new(),
            chapters: Vec::new(),
            stereo3d: false,
            uhd: false,
            hdr: String::new(),
            movie_only: false,
            program: ProgramReading::default(),
            inconsistencies: BTreeMap::new(),
            second_opinion: None,
        }
    }
}

/// What the static reading of the disc's program gave.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramReading {
    /// "hdmv" (movie objects were read), "bdj" (first play or title 1 is Java), "none" (a copy
    /// without a program).
    pub kind: String,
    /// The playlists first play is sure to play, whatever the player's state.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub certain: Vec<i32>,
    /// Playlist, object and jump operands that were registers of unknown value.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unknown: i32,
    /// The reading ran out of budget.
    #[serde(default, skip_serializing_if = "is_false")]
    pub incomplete: bool,
    /// How many Java class files were read for constants.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bdj_classes: i32,
    /// How many of the disc's playlists they name.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bdj_named: i32,
}

/// One cut of a film with several.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edition {
    /// Its playlist.
    pub playlist: i32,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// The playing time it has in common with the main playlist.
    #[serde(rename = "sharedSec")]
    pub shared: f64,
    /// The time of video that only this cut has among the editions.
    #[serde(rename = "ownSec")]
    pub own: f64,
    /// "longest cut", "shortest cut" or "cut" for those between.
    pub label: String,
    /// Its chapters.
    pub chapters: i32,
    /// It is the main playlist.
    #[serde(default, skip_serializing_if = "is_false")]
    pub main: bool,
    /// The disc's program is seen to play it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_program: bool,
}

/// A group of playlists that play the same set of segments.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cluster {
    /// The member that stands for the group: the one in the most natural order.
    pub kept: i32,
    /// All members.
    pub size: i32,
    /// Those in a less natural order.
    pub shuffled: i32,
    /// Those in exactly the kept one's order.
    pub duplicates: i32,
    /// The kept member's distinct playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// More than one member is in an equally natural order and nothing else tells them apart.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ambiguous: bool,
}

/// One stretch of a play-all playlist.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// 1-based.
    pub index: i32,
    /// The first play item, inclusive.
    pub first_item: i32,
    /// The last play item, inclusive.
    pub last_item: i32,
    /// Where it starts, in seconds of playing time.
    #[serde(rename = "startSec")]
    pub start: f64,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// The per-episode playlist this part matches, if one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<i32>,
}

/// Another reader's account of the disc, to compare with. The libbluray module fills one in from
/// a user-installed libbluray.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondOpinion {
    /// "libbluray 1.3.4".
    pub source: String,
    /// The playlist it would play as the feature, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<i32>,
    /// The playlists as it sees them.
    pub titles: Vec<SecondOpinionTitle>,
}

/// One playlist as the other reader sees it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondOpinionTitle {
    /// Its number.
    pub playlist: i32,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// Its chapters.
    pub chapters: i32,
    /// Its angles.
    pub angles: i32,
    /// In seconds of playing time, when the reader gives them.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub chapter_starts: Vec<f64>,
}

/// How the second opinion compares.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondOpinionReport {
    /// The other reader.
    pub source: String,
    /// Its pick, if it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<i32>,
    /// It picks the same playlist, or one that plays the same segments in the same order.
    pub agrees_on_main: bool,
    /// The first fifty differences.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub disagreements: Vec<Disagreement>,
    /// Counts disagreements past the first fifty.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: i32,
}

/// One difference between this engine and a second opinion.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Disagreement {
    /// The playlist it is about; `None` for the disc as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<i32>,
    /// main, present, duration, chapters, chapterTimes, angles.
    pub field: String,
    /// What this engine says.
    pub ours: String,
    /// What the other reader says.
    pub theirs: String,
    /// A remark.
    #[serde(default, skip_serializing_if = "is_blank")]
    pub note: String,
}

impl Ranking {
    /// The scored playlist by number; `None` for no playlist.
    pub fn candidate(&self, playlist: impl Into<Option<i32>>) -> Option<&Candidate> {
        let n = playlist.into()?;
        self.candidates.iter().find(|c| c.playlist_num == n)
    }
}

/// Tunes the scoring. Scores are in "minutes of distinct video": a weight of 15 is worth as much
/// as a quarter of an hour of unique segments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// Per minute of distinct, readable video.
    pub distinct_per_minute: f64,
    /// Names a clip whose .clpi or .m2ts is missing.
    pub missing_clip: f64,
    /// Names a clip whose .m2ts is empty.
    pub zero_size: f64,
    /// Any item's in/out time is outside the clip's time base.
    pub out_of_range_any: f64,
    /// Times the share of such items.
    pub out_of_range_share: f64,
    /// Times the share of play time spent on repeats.
    pub repeats: f64,
    /// Any join goes back (a lower clip, or earlier in the same clip).
    pub back_jump_any: f64,
    /// Times the share of joins that go back.
    pub back_jump_share: f64,
    /// Times the share of joins that continue seamlessly (PTS or SPN).
    pub continuity: f64,
    /// Another playlist's segments in a less natural order.
    pub shuffled: f64,
    /// Identical to a lower-numbered playlist (tie breaker).
    pub duplicate: f64,
    /// Most items are under a second, or a few seconds, long.
    pub segment_spam: f64,
    /// Chapter marks point nowhere.
    pub bad_chapters: f64,
    /// Three or more chapters of sensible, even length.
    pub regular_chapters: f64,
    /// Among the long playlists, has the most audio streams.
    pub audio_match: f64,
    /// Among the long playlists, has the most PG streams.
    pub subtitle_match: f64,
    /// Its clips hold the most bytes.
    pub largest_size: f64,
    /// A 3D playlist (the 2D one is preferred: it plays here as 2D).
    pub stereo3d: f64,
    /// First play reaches it by itself.
    pub first_play: f64,
    /// Title 1 reaches it.
    pub title_one: f64,
    /// A title's HDMV program plays it.
    pub menu_reference: f64,
    /// The BD-J object of first play or title 1 lists it among a few.
    pub bdj_listed: f64,
    /// Times the share of play time on clips whose stream file is cut short.
    pub truncated: f64,
    /// Times the share of joins that only go forward on the disc.
    pub forward: f64,
    /// An item claims to continue its clock from the last one and does not.
    pub bad_connection: f64,
    /// The Java program has a locator or file name for it.
    pub bdj_locator: f64,
    /// The Java program has its five digits as a string.
    pub bdj_name: f64,
    /// The Java program pushes its number, and few other long playlists'.
    pub bdj_number: f64,
    /// Nothing tells it from a sibling of the same video.
    pub ambiguous: f64,
    /// Times the share of joins that go back inside one clip.
    pub rewind: f64,
}

/// The weights `Disc::main_playlist` uses.
pub const DEFAULT_WEIGHTS: Weights = Weights {
    distinct_per_minute: 1.0,
    missing_clip: -40.0,
    zero_size: -40.0,
    out_of_range_any: -10.0,
    out_of_range_share: -20.0,
    repeats: -30.0,
    back_jump_any: -5.0,
    back_jump_share: -35.0,
    continuity: 5.0,
    shuffled: -25.0,
    duplicate: -0.5,
    segment_spam: -30.0,
    bad_chapters: -10.0,
    regular_chapters: 3.0,
    audio_match: 2.0,
    subtitle_match: 1.0,
    largest_size: 5.0,
    stereo3d: -1.0,
    first_play: 15.0,
    title_one: 10.0,
    menu_reference: 4.0,
    bdj_listed: 4.0,
    truncated: -30.0,
    forward: 2.0,
    bad_connection: -3.0,
    bdj_locator: 8.0,
    bdj_name: 5.0,
    bdj_number: 2.0,
    ambiguous: 0.0,
    rewind: -40.0,
};

impl Default for Weights {
    fn default() -> Self {
        DEFAULT_WEIGHTS
    }
}

/// What the caller knows beyond the disc's structures.
#[derive(Debug, Clone, Default)]
pub struct RankOptions {
    /// The size in bytes of each clip's .m2ts file (-1 when the file is missing). `None` reads
    /// them from the disc's source when it has one; a disc without a source is ranked without
    /// them.
    pub clip_sizes: Option<HashMap<String, i64>>,
    /// Replaces `DEFAULT_WEIGHTS`.
    pub weights: Option<Weights>,
    /// Where each clip's stream file begins on the disc, in bytes from the start of the image. A
    /// film's clips lie in playing order (a player cannot seek back between them without a
    /// pause), so the order is evidence. `None` reads them from an image's source; a folder of
    /// files has none.
    pub clip_offsets: Option<HashMap<String, i64>>,
    /// Another reader's account of the disc to compare with; `None` for none.
    pub second_opinion: Option<SecondOpinion>,
    /// Skips the static reading of a BD-J disc's JAR files.
    pub no_bdj: bool,
}

// --------------------------------------------------------------------------------- the working

/// Durations that steer the classification.
pub(crate) const MIN_FEATURE_SEC: f64 = 20.0 * 60.0;
pub(crate) const STUB_SEC: f64 = 15.0;
pub(crate) const TRAILER_SEC: f64 = 4.0 * 60.0;
pub(crate) const FEATURETTE_SEC: f64 = 45.0 * 60.0;
pub(crate) const MIN_EPISODE_SEC: f64 = 8.0 * 60.0;
pub(crate) const MAX_EPISODE_SEC: f64 = 75.0 * 60.0;
pub(crate) const EPISODE_TOLERANT: f64 = 0.15;
/// What half of an episode as long as two lasts at least.
pub(crate) const DOUBLE_HALF_SEC: f64 = 18.0 * 60.0;
pub(crate) const DOUBLE_TOLERANT: f64 = 0.05;
/// The most playlists a BD-J object may name and still point at the feature: one that names every playlist on
/// the disc says nothing about which is the film.
const MAX_BDJ_LISTED: usize = 10;

/// One stretch of a clip. The clip is its place in the sorted list of the clip names the
/// playlists use, so keys order as the names do and compare in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SegKey {
    pub clip: u32,
    pub stc: i32,
    pub in_: u32,
    pub out: u32,
}

impl SegKey {
    pub(crate) fn dur(&self) -> f64 {
        if self.out <= self.in_ { 0.0 } else { ticks45(self.out - self.in_) }
    }
}

/// What one playlist's structure says.
pub(crate) struct Feat {
    pub c: Candidate,
    pub pl: Arc<Playlist>,
    /// Readable segments in play order.
    pub seq: Vec<SegKey>,
    pub set: FxSet<SegKey>,
    /// The set, sorted.
    pub keys: Vec<SegKey>,
    pub set_hash: u64,
    pub seq_hash: u64,
    pub total: f64,
    /// Play time of readable segments.
    pub valid: f64,
    pub missing: usize,
    pub zero: usize,
    pub past_end: usize,
    pub before: usize,
    /// Items that can't be read (no clip information, or past the clip's end).
    pub invalid: usize,
    pub joins: usize,
    /// Joins where time or the packet map carries straight on.
    pub carry: usize,
    /// Those, and joins onto the very next clip on the disc.
    pub cont: usize,
    /// Joins that only go forward on the disc.
    pub fwd: usize,
    /// Joins that go back.
    pub back: usize,
    /// Those that go back inside one clip: no film does that.
    pub rewinds: usize,
    /// The sum of every join's evidence, each from -1 to 1.
    pub order: f64,
    pub bad_cc: usize,
    /// Play time on clips whose stream file is cut short.
    pub short_time: f64,
    pub tiny: usize,
    pub short: usize,
    pub video: bool,
    pub audio: bool,
    /// A play item carries menu graphics (an IG stream).
    pub graphics: bool,
    pub eligible: bool,
    /// Some of it reads: a last resort when nothing is eligible.
    pub partial: bool,
    pub marks: Vec<f64>,
    pub bad_marks: bool,
    /// How strongly the disc's program points at it: 3 first play, 2 title 1, 1 a title or the
    /// Java program.
    pub nav: i32,
}

impl Feat {
    /// How well the joins follow on, from 0 to 1; 1 for a single item.
    pub(crate) fn natural(&self) -> f64 {
        if self.joins == 0 {
            return 1.0;
        }
        (self.order / self.joins as f64 + 1.0) / 2.0
    }
}

/// The ranking's work in progress: a `Feat` for each playlist in number order, and the order the
/// candidates have been put in.
pub(crate) struct Rk<'a> {
    pub feats: Vec<Feat>,
    pub by_num: FxMap<i32, usize>,
    /// Indexes into `feats`, the candidates in rank order.
    pub order: Vec<usize>,
    /// The clip names the playlists use, sorted; `SegKey::clip` indexes it.
    pub names: Vec<&'a str>,
}

impl Rk<'_> {
    pub(crate) fn get(&self, num: impl Into<Option<i32>>) -> Option<&Feat> {
        self.by_num.get(&num.into()?).map(|&i| &self.feats[i])
    }

    pub(crate) fn cand(&self, num: impl Into<Option<i32>>) -> Option<&Candidate> {
        self.get(num).map(|f| &f.c)
    }
}

/// What ranking knows about the disc besides its playlists.
struct RankCtx<'a> {
    d: &'a Disc,
    names: Vec<&'a str>,
    index: FxMap<&'a str, u32>,
    clips: Vec<Option<&'a Arc<Clip>>>,
    sizes: Vec<Option<i64>>,
    /// The clips in the order they lie on the disc; `None` when unknown.
    rank_of: Option<Vec<Option<usize>>>,
}

pub(crate) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub(crate) fn plural_word(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

pub(crate) fn clip_number(s: &str) -> Option<i64> {
    s.parse().ok()
}

/// Ranks clips by where they lie on the disc. `None` when fewer than two positions are known,
/// they are all the same, or they are simply in the order of the clips' names.
fn clip_order(at: &HashMap<String, i64>) -> Option<HashMap<&str, usize>> {
    if at.len() < 2 {
        return None;
    }
    let mut names: Vec<&str> = at.keys().map(String::as_str).collect();
    names.sort_by(|a, b| at[*a].cmp(&at[*b]).then_with(|| a.cmp(b)));
    if at[names[0]] == at[names[names.len() - 1]] {
        return None;
    }
    // Clips that lie in the order of their names say nothing the names do not: an image rebuilt
    // from a folder of files is laid out that way whatever order the film plays in. Only a layout
    // that departs from the names is the disc's own.
    if names.windows(2).all(|w| w[0] < w[1]) {
        return None;
    }
    Some(names.into_iter().enumerate().map(|(i, n)| (n, i)).collect())
}

/// Where a clip's time base ends, with the same wrap-around the on-disc 32-bit words have.
fn near(a: u32, b: u32) -> bool {
    let d = i64::from(a) - i64::from(b);
    d > -45000 && d < 45000
}

const FNV_OFFSET: u64 = 14_695_981_039_346_656_037;
const FNV_PRIME: u64 = 1_099_511_628_211;

fn hash_key(mut h: u64, names: &[&str], k: &SegKey) -> u64 {
    for b in names[k.clip as usize].bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }
    for v in [k.stc as u32, k.in_, k.out] {
        for s in [0, 8, 16, 24] {
            h = (h ^ u64::from((v >> s) as u8)).wrapping_mul(FNV_PRIME);
        }
    }
    (h ^ 0xff).wrapping_mul(FNV_PRIME)
}

fn video_format(f: i32) -> &'static str {
    match f {
        1 => "480i",
        2 => "576i",
        3 => "480p",
        4 => "1080i",
        5 => "720p",
        6 => "1080p",
        7 => "576p",
        8 => "2160p",
        _ => "",
    }
}

/// Names the dynamic range of a playlist's main video.
pub(crate) fn hdr_name(pl: &Playlist) -> &'static str {
    let Some(it) = pl.items.first() else { return "" };
    let Some(v) = it.video.first() else { return "" };
    if !it.dv.is_empty() || v.dynamic_range == 2 {
        "Dolby Vision"
    } else if v.hdr10_plus {
        "HDR10+"
    } else if v.dynamic_range == 1 {
        "HDR10"
    } else {
        ""
    }
}

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl<'a> RankCtx<'a> {
    fn id(&self, name: &str) -> u32 {
        self.index.get(name).copied().unwrap_or(0)
    }

    /// Reads one playlist's structure.
    fn measure(&self, pl: &Arc<Playlist>) -> Feat {
        let d = self.d;
        let n = pl.items.len();
        let mut f = Feat {
            c: Candidate {
                playlist_num: pl.number,
                items: count(n),
                pl: Some(Arc::clone(pl)),
                cluster: pl.number,
                cluster_size: 1,
                continuity: 1.0,
                ..Default::default()
            },
            pl: Arc::clone(pl),
            seq: Vec::new(),
            set: FxSet::with_capacity_and_hasher(n, FxBuild::default()),
            keys: Vec::new(),
            set_hash: 0,
            seq_hash: FNV_OFFSET,
            total: 0.0,
            valid: 0.0,
            missing: 0,
            zero: 0,
            past_end: 0,
            before: 0,
            invalid: 0,
            joins: 0,
            carry: 0,
            cont: 0,
            fwd: 0,
            back: 0,
            rewinds: 0,
            order: 0.0,
            bad_cc: 0,
            short_time: 0.0,
            tiny: 0,
            short: 0,
            video: false,
            audio: false,
            graphics: false,
            eligible: false,
            partial: false,
            marks: Vec::new(),
            bad_marks: false,
            nav: 0,
        };
        let mut clips: FxSet<u32> = FxSet::default();
        let mut starts = Vec::with_capacity(n);
        let mut ids: Vec<u32> = Vec::with_capacity(n);
        f.seq.reserve(n);
        for (i, it) in pl.items.iter().enumerate() {
            let dur = it.duration();
            starts.push(f.total);
            f.total += dur;
            if dur < 1.0 {
                f.tiny += 1;
            } else if dur < 10.0 {
                f.short += 1;
            }
            let id = self.id(&it.clip);
            ids.push(id);
            let mut bad = false;
            let cl = self.clips[id as usize];
            if !d.clips.is_empty() {
                match cl {
                    None => {
                        f.missing += 1;
                        bad = true;
                    }
                    Some(cl) => {
                        let end = cl.end_pts(it.stc_id);
                        if end > 0 && it.out > end.wrapping_add(45000) {
                            f.past_end += 1;
                            bad = true;
                        } else if let Some(st) = clip_start(cl, it.stc_id)
                            && st > 0
                            && u64::from(it.in_) + 45000 < u64::from(st)
                        {
                            f.before += 1;
                        }
                    }
                }
            }
            // A stream file that is missing or empty marks a decoy, but doesn't rule the playlist
            // out: a copy of a disc's structure without its video must still be described.
            if let Some(s) = self.sizes[id as usize]
                && !bad
            {
                match clip_file_state(cl.map(|c| &**c), s, true) {
                    ClipState::FileMissing => f.missing += 1,
                    ClipState::FileEmpty => f.zero += 1,
                    ClipState::FileShort => f.short_time += dur,
                    _ => {}
                }
            }
            if bad {
                f.invalid += 1;
            } else {
                let k = SegKey { clip: id, stc: it.stc_id, in_: it.in_, out: it.out };
                f.seq.push(k);
                f.seq_hash = hash_key(f.seq_hash, &self.names, &k);
                f.valid += dur;
                if f.set.insert(k) {
                    f.c.distinct += dur;
                }
                if clips.insert(id) {
                    match self.sizes[id as usize] {
                        Some(s) if s > 0 => f.c.size += s,
                        _ => {
                            if let Some(cl) = cl {
                                f.c.size += cl.size();
                            }
                        }
                    }
                }
            }
            f.c.angles = f.c.angles.max(count(it.angles.len()));
            if i > 0 {
                f.joins += 1;
                let (e, bad_cc) = self.join(&pl.items[i - 1], ids[i - 1], it, id);
                f.order += e;
                if e >= 0.99 {
                    f.carry += 1;
                }
                if e >= 0.75 {
                    f.cont += 1;
                } else if e > 0.0 {
                    f.fwd += 1;
                } else if e < 0.0 {
                    f.back += 1;
                    if e <= -0.99 {
                        f.rewinds += 1;
                    }
                }
                if bad_cc {
                    f.bad_cc += 1;
                }
            }
        }
        if f.joins > 0 {
            f.c.continuity = (f.order / f.joins as f64 * 1000.0).round() / 1000.0;
        }
        f.c.duration = f.total;
        f.c.clips = count(clips.len());
        if let Some(first) = pl.items.first() {
            f.video = !first.video.is_empty();
            f.audio = !first.audio.is_empty();
            f.graphics = pl.items.iter().any(|it| !it.ig.is_empty());
            f.c.audio = count(first.audio.len());
            f.c.subtitles = count(first.pg.len());
            for a in first.audio.iter() {
                if !a.lang.is_empty() && !f.c.languages.contains(&a.lang) {
                    f.c.languages.push(a.lang.clone());
                }
            }
            for a in first.pg.iter() {
                if !a.lang.is_empty() && !f.c.subtitle_languages.contains(&a.lang) {
                    f.c.subtitle_languages.push(a.lang.clone());
                }
            }
            if f.video {
                let v = &first.video[0];
                f.c.video = format!("{} {}", video_format(v.format), v.coding_name()).trim().to_string();
                let h = hdr_name(pl);
                if !h.is_empty() {
                    f.c.video.push(' ');
                    f.c.video.push_str(h);
                    f.c.flags |= Flag::HDR;
                }
                if v.format == 8 {
                    f.c.flags |= Flag::UHD;
                }
                if pl.stereo3d {
                    f.c.video.push_str(" 3D");
                }
            }
        }
        for m in &pl.marks {
            if m.type_ != 1 {
                continue;
            }
            f.c.chapters += 1;
            if m.item >= n {
                f.bad_marks = true;
                continue;
            }
            let mut t = starts[m.item];
            let in_ = pl.items[m.item].in_;
            if m.time > in_ {
                t += ticks45(m.time - in_);
            }
            f.marks.push(t);
        }
        f.keys = f.set.iter().copied().collect();
        f.keys.sort_unstable();
        f.set_hash = FNV_OFFSET;
        for k in &f.keys {
            f.set_hash = hash_key(f.set_hash, &self.names, k);
        }
        f.eligible = n > 0 && f.invalid == 0 && f.c.distinct > 0.0 && (f.video || f.audio);
        f.partial = !f.eligible && f.c.distinct > 0.0 && (f.video || f.audio);
        f
    }

    /// Weighs the evidence at the seam between two play items, from -1 (the second goes back on
    /// the disc) to 1 (it carries on exactly where the first stopped). In falling order of
    /// weight:
    ///
    /// - the same clip and time base, the second item starting where the first ended in time, or
    ///   at the same entry point of the clip's packet map: 1;
    /// - another clip whose time carries on from the first's (studios cut one encode into clips,
    ///   and the clock runs through): 1;
    /// - another clip whose times lie wholly after the first's 0.5, wholly before -0.8 (the same
    ///   clock, with a gap: a cut that leaves scenes out, or a shuffle);
    /// - on an image, where the clips lie: the very next clip on the disc 0.8, any later one 0.5,
    ///   an earlier one -0.8. A film's clips are laid out in playing order, because a player
    ///   cannot seek back between two seamless items;
    /// - with nothing better, the clip numbers: a whole clip following a whole clip of a higher
    ///   number 0.5, a higher number 0.25, a lower one -0.5.
    ///
    /// The second value reports an item that says it continues the last one's clock (connection
    /// condition 6) while its time does not follow on.
    fn join(&self, a: &PlayItem, ida: u32, b: &PlayItem, idb: u32) -> (f64, bool) {
        let pts = near(a.out, b.in_);
        let ca = self.clips[ida as usize];
        let cb = self.clips[idb as usize];
        if ida == idb {
            if pts && a.stc_id == b.stc_id {
                return (1.0, false);
            }
            if let Some(ca) = ca
                && !ca.ep_maps.is_empty()
                && a.stc_id == b.stc_id
                && b.in_ >= a.in_
            {
                let pid = ca.video_pid();
                if let (Some(ea), Some(eb)) = (ca.entry_at(pid, a.stc_id, a.out), ca.entry_at(pid, b.stc_id, b.in_))
                    && ea.spn == eb.spn
                {
                    return (1.0, false);
                }
            }
            if a.stc_id != b.stc_id {
                return (if b.stc_id > a.stc_id { 0.5 } else { -1.0 }, false);
            }
            if u64::from(b.in_) + 45000 >= u64::from(a.out) {
                return (0.3, false); // skips ahead in the same clip
            }
            return (-1.0, false);
        }
        // Different clips. A clock that runs through both is the best evidence, but two clips
        // that are each under two seconds long would "continue" from anything.
        if pts && a.duration() >= 2.0 && b.duration() >= 2.0 {
            return (1.0, false);
        }
        let bad_cc = b.connection_condition == 6 && !pts;
        // Clips cut from one encode keep its clock, so their times do not overlap, and which
        // comes later is plain. Clips that each start their clock afresh overlap, and say
        // nothing.
        if a.duration() >= 2.0 && b.duration() >= 2.0 {
            if b.in_ >= a.out {
                return (0.5, bad_cc);
            }
            if b.out <= a.in_ {
                return (-0.8, bad_cc);
            }
        }
        if let Some(rank) = &self.rank_of
            && let (Some(ra), Some(rb)) = (rank[ida as usize], rank[idb as usize])
        {
            if rb == ra + 1 {
                return (0.8, bad_cc);
            }
            if rb > ra {
                return (0.5, bad_cc);
            }
            return (-0.8, bad_cc);
        }
        let mut ascending = idb > ida;
        if let (Some(na), Some(nb)) = (clip_number(&a.clip), clip_number(&b.clip)) {
            ascending = nb > na;
        }
        if !ascending {
            return (-0.5, bad_cc);
        }
        if let (Some(ca), Some(cb)) = (ca, cb) {
            let end_a = ca.end_pts(a.stc_id);
            if end_a > 0
                && near(a.out, end_a)
                && let Some(st_b) = clip_start(cb, b.stc_id)
                && near(b.in_, st_b)
            {
                return (0.5, bad_cc);
            }
        }
        (0.25, bad_cc)
    }
}

/// Applies the signals one playlist carries by itself.
fn score_playlist(f: &mut Feat, w: &Weights) {
    let n = f.pl.items.len();
    let c = &mut f.c;
    c.note(
        "distinct",
        w.distinct_per_minute * c.distinct / 60.0,
        Flag(0),
        format!("distinct video: {} of unique, readable segments (plays {})", fmt_dur(c.distinct), fmt_dur(c.duration)),
    );
    if f.missing > 0 {
        c.note(
            "missingClip",
            w.missing_clip,
            Flag::MISSING_CLIP,
            format!("{} of {n} play items name a clip whose information or stream file is missing", f.missing),
        );
    }
    if f.zero > 0 {
        c.note("zeroSize", w.zero_size, Flag::ZERO_SIZE, format!("{} of {n} play items name a clip whose stream file is empty", f.zero));
    }
    if f.short_time > 0.0 && f.total > 0.0 {
        let share = f.short_time / f.total;
        c.note(
            "truncated",
            w.truncated * share,
            Flag::TRUNCATED,
            format!(
                "{:.0}% of its play time is on clips whose stream file is shorter than the clip information says (a copy cut short)",
                share * 100.0
            ),
        );
    }
    let bad = f.past_end + f.before;
    if bad > 0 {
        let share = bad as f64 / n.max(1) as f64;
        c.note(
            "outOfRange",
            w.out_of_range_any + w.out_of_range_share * share,
            Flag::OUT_OF_RANGE,
            format!("{bad} of {n} play items start before or end after their clip's time base"),
        );
    }
    if f.valid > 0.0 && f.seq.len() > f.set.len() {
        let rep = 1.0 - c.distinct / f.valid;
        if rep >= 0.2 {
            c.note(
                "repeats",
                w.repeats * rep,
                Flag::REPEATS,
                format!("{:.0}% of its play time replays segments it already played ({} repeats)", rep * 100.0, f.seq.len() - f.set.len()),
            );
        }
    }
    if f.back > 0 {
        let share = f.back as f64 / f.joins.max(1) as f64;
        c.note(
            "backJumps",
            w.back_jump_any + w.back_jump_share * share,
            Flag(0),
            format!("plays its clips out of order ({} of {} joins go back)", f.back, f.joins),
        );
    }
    if f.rewinds > 0 {
        let share = f.rewinds as f64 / f.joins.max(1) as f64;
        c.note(
            "rewinds",
            w.rewind * share,
            Flag(0),
            format!("{} of {} joins go back to an earlier part of the clip just played, which a film never does", f.rewinds, f.joins),
        );
    }
    if f.joins > 0 && f.cont > 0 {
        c.note(
            "continuity",
            w.continuity * f.cont as f64 / f.joins as f64,
            Flag(0),
            format!(
                "{} of {} joins continue where the last segment ended (presentation time, clip packet map, or the next clip on the disc)",
                f.cont, f.joins
            ),
        );
    }
    if f.joins > 0 && f.fwd > 0 {
        c.note(
            "forward",
            w.forward * f.fwd as f64 / f.joins as f64,
            Flag(0),
            format!("{} of {} joins go forward on the disc without continuing in time", f.fwd, f.joins),
        );
    }
    if f.bad_cc > 0 {
        c.note(
            "badConnection",
            w.bad_connection,
            Flag(0),
            format!("{} play items say they continue the last one's clock, and their times do not follow on", f.bad_cc),
        );
    }
    if (f.tiny >= 10 && f.tiny * 2 >= n) || (n >= 20 && (f.tiny + f.short) * 2 >= n) {
        c.note(
            "segmentSpam",
            w.segment_spam,
            Flag::SEGMENT_SPAM,
            format!("{} of {n} play items are under 10 seconds long ({} under a second)", f.tiny + f.short, f.tiny),
        );
    }
    if f.bad_marks {
        c.note("badChapters", w.bad_chapters, Flag::BAD_CHAPTERS, "its chapter marks name play items that don't exist".to_string());
    }
    let k = f.marks.len();
    if k >= 3 && c.duration > 0.0 {
        let mut marks = f.marks.clone();
        marks.sort_by(f64::total_cmp);
        let mut lens = Vec::with_capacity(k);
        for (i, s) in marks.iter().enumerate() {
            let e = if i + 1 < k { marks[i + 1] } else { c.duration };
            lens.push(e - s);
        }
        let mean = (c.duration - marks[0]) / k as f64;
        let v: f64 = lens.iter().map(|l| (l - mean) * (l - mean)).sum();
        if mean > 0.0 {
            let cv = (v / k as f64).sqrt() / mean;
            if cv < 0.8 && (60.0..=20.0 * 60.0).contains(&mean) {
                c.note(
                    "regularChapters",
                    w.regular_chapters,
                    Flag(0),
                    format!("{k} chapters of even length (about {} each)", fmt_dur(mean)),
                );
            }
        }
    }
    if f.pl.stereo3d {
        c.note("stereo3D", w.stereo3d, Flag::STEREO_3D, "has a 3D (MVC) dependent view; it plays here as 2D".to_string());
    }
    if c.angles > 1 {
        c.note("multiAngle", 0.0, Flag::MULTI_ANGLE, format!("has {} angles", c.angles));
    }
    if !f.video && f.audio {
        c.note("audioOnly", 0.0, Flag::AUDIO_ONLY, "has sound and no video".to_string());
    }
}

/// How many segments the two sets have in common.
pub(crate) fn overlap(a: &FxSet<SegKey>, b: &FxSet<SegKey>) -> usize {
    let (a, b) = if a.len() > b.len() { (b, a) } else { (a, b) };
    a.iter().filter(|k| b.contains(*k)).count()
}

/// The playing time of the segments two playlists share.
fn overlap_time(a: &Feat, b: &Feat) -> f64 {
    let (a, b) = if a.keys.len() > b.keys.len() { (b, a) } else { (a, b) };
    let mut t = 0.0;
    for k in &a.keys {
        if b.set.contains(k) {
            t += k.dur();
        }
    }
    t
}

/// How many playlists every other one is compared with when looking for scrambled copies. It is
/// what keeps a disc of thousands of playlists from costing millions of comparisons.
const MAX_REFERENCES: usize = 24;

/// Joins that carry on (time, packet map, the next clip on the disc) are strong evidence and
/// weigh most; then what the disc's program points at; clip numbers and "later on the disc"
/// weigh least, so they only decide when nothing else speaks.
fn rate(f: &Feat) -> f64 {
    let strong = if f.joins > 0 { f.cont as f64 / f.joins as f64 } else { 0.0 };
    strong * 10.0 + f64::from(f.nav) * 2.0 + f.natural()
}

/// Compares playlists: duplicates, shuffled copies, and the clusters they form. Feats are in
/// playlist number order.
fn cross_playlist(r: &mut Ranking, feats: &mut [Feat], w: &Weights) {
    // Siblings that play the same set of segments: the one in the most natural order stands (the
    // disc's program breaking ties); the others are shuffled copies, or duplicates.
    let mut groups: FxMap<u64, Vec<usize>> = FxMap::default();
    let mut order: Vec<u64> = Vec::new();
    for (i, f) in feats.iter().enumerate() {
        if f.set.is_empty() {
            continue;
        }
        let mut h = f.set_hash;
        // Two different sets under one hash would be told apart here; the hash is then stepped on
        // until it finds its own group.
        loop {
            match groups.get(&h) {
                Some(g) if !g.is_empty() && feats[g[0]].keys != f.keys => h = h.wrapping_add(1),
                _ => break,
            }
        }
        let g = groups.entry(h).or_default();
        if g.is_empty() {
            order.push(h);
        }
        g.push(i);
    }
    for h in &order {
        let g = &groups[h];
        if g.len() < 2 {
            continue;
        }
        let mut keep = g[0];
        for &fi in &g[1..] {
            if rate(&feats[fi]) > rate(&feats[keep]) + 1e-9 {
                keep = fi;
            }
        }
        let keep_rate = rate(&feats[keep]);
        let keep_num = feats[keep].c.playlist_num;
        let mut cl = Cluster { kept: keep_num, size: count(g.len()), duration: feats[keep].c.distinct, ..Default::default() };
        let mut first: FxMap<u64, usize> = FxMap::default(); // by sequence: the lowest-numbered playlist in each order
        let mut tied: Vec<usize> = Vec::new();
        let g0_num = feats[g[0]].c.playlist_num;
        for &fi in g {
            feats[fi].c.cluster = g0_num;
            feats[fi].c.cluster_size = count(g.len());
            let seen = first.get(&feats[fi].seq_hash).copied();
            if let Some(e) = seen
                && feats[e].seq == feats[fi].seq
            {
                let e_num = feats[e].c.playlist_num;
                feats[fi].c.note(
                    "duplicate",
                    w.duplicate,
                    Flag::DUPLICATE,
                    format!("plays the same segments in the same order as playlist {e_num:05}"),
                );
                if feats[fi].seq == feats[keep].seq {
                    cl.duplicates += 1;
                } else if rate(&feats[fi]) < keep_rate - 1e-9 {
                    cl.shuffled += 1;
                }
                continue;
            } else if seen.is_none() {
                first.insert(feats[fi].seq_hash, fi);
            }
            if fi == keep {
            } else if rate(&feats[fi]) < keep_rate - 1e-9 {
                feats[fi].c.note(
                    "shuffled",
                    w.shuffled,
                    Flag::SHUFFLED,
                    format!("plays the same segments as playlist {keep_num:05} in a less natural order"),
                );
                cl.shuffled += 1;
            } else {
                tied.push(fi);
            }
        }
        if !tied.is_empty() {
            cl.ambiguous = true;
            let said = plural_word(tied.len(), "playlist", "playlists");
            tied.push(keep);
            for fi in tied {
                feats[fi].c.note(
                    "ambiguous",
                    w.ambiguous,
                    Flag::AMBIGUOUS,
                    format!(
                        "{said} of the same segments in other orders follow on just as well, and the disc's program does not single one out"
                    ),
                );
            }
        }
        if r.clusters.len() < 64 {
            r.clusters.push(cl);
        }
    }
    r.clusters.sort_by_key(|c| Reverse(c.size));
    // A playlist that jumps about more than another and mostly plays its segments is a scrambled
    // copy of it. Every playlist is compared with a few references only: the long ones that jump
    // about least.
    let mut refs: Vec<usize> = (0..feats.len())
        .filter(|&i| {
            let f = &feats[i];
            f.eligible && !f.set.is_empty() && !f.c.flags.has(Flag::SHUFFLED) && !f.c.flags.has(Flag::DUPLICATE)
        })
        .collect();
    refs.sort_by(|&x, &y| {
        let (a, b) = (&feats[x], &feats[y]);
        a.back
            .cmp(&b.back)
            .then_with(|| b.c.distinct.partial_cmp(&a.c.distinct).unwrap_or(Ordering::Equal))
            .then_with(|| b.natural().partial_cmp(&a.natural()).unwrap_or(Ordering::Equal))
    });
    refs.truncate(MAX_REFERENCES);
    for ai in 0..feats.len() {
        let a = &feats[ai];
        if a.back == 0 || a.set.is_empty() || a.c.flags.has(Flag::SHUFFLED) {
            continue;
        }
        let mut hit = None;
        for &bi in &refs {
            let b = &feats[bi];
            if ai == bi || a.back <= b.back || a.set_hash == b.set_hash {
                continue;
            }
            // By playing time, not by count: a copy padded with fake clips of half a second each
            // is still a copy.
            let n = overlap(&a.set, &b.set);
            let ov = overlap_time(a, b);
            if (ov >= 0.8 * a.c.distinct && ov >= 0.5 * b.c.distinct) || (n * 5 >= a.set.len() * 4 && n * 2 >= b.set.len()) {
                hit = Some(b.c.playlist_num);
                break;
            }
        }
        if let Some(bn) = hit {
            feats[ai].c.note("shuffled", w.shuffled, Flag::SHUFFLED, format!("plays playlist {bn:05}'s segments in a scrambled order"));
        }
    }
}

use std::cmp::Reverse;

/// Walks the playlists a static reach plays, in order, and returns the first long readable one
/// with those passed before it.
fn reach_target(reach: &Reach, rk: &Rk, min_dur: f64) -> (Option<i32>, Vec<i32>) {
    let mut intros = Vec::new();
    for &n in &reach.playlists {
        let Some(f) = rk.get(n) else { continue };
        if !f.eligible {
            continue;
        }
        if f.c.distinct >= min_dur {
            return (Some(n), intros);
        }
        intros.push(n);
    }
    (None, intros)
}

/// How many playlists one title's program may lead to and still count as pointing at them. A
/// program that could play any of hundreds, picked by a register, points at none.
const MAX_TITLE_CHOICE: usize = 8;

fn longest_eligible(feats: &[Feat]) -> f64 {
    feats.iter().filter(|f| f.eligible).fold(0.0, |m, f| m.max(f.c.distinct))
}

/// Applies what the disc's own program says: the static reading of its movie objects, and of its
/// Java program's constants.
fn program_signals(d: &Disc, r: &mut Ranking, rk: &mut Rk, w: &Weights, opt: &RankOptions) {
    let longest = longest_eligible(&rk.feats);
    let mut min_dur = MIN_FEATURE_SEC.min(longest * 0.5);
    if min_dur <= 0.0 {
        min_dur = 1.0;
    }
    r.program.kind = "none".into();
    let ix = &d.index;
    let fp_bdj = ix.first_play.kind == ObjectKind::Bdj;
    let t1_bdj = ix.titles.first().is_some_and(|t| t.object.kind == ObjectKind::Bdj);
    r.bdj = fp_bdj || t1_bdj;
    if r.bdj {
        r.program.kind = "bdj".into();
    } else if !d.movie_objects.is_empty() {
        r.program.kind = "hdmv".into();
    }
    if !fp_bdj {
        let reach = d.first_play_reach();
        r.program.unknown = reach.unknown;
        r.program.incomplete = reach.incomplete;
        r.program.certain = reach.certain.clone();
        let (fp, intros) = reach_target(&reach, rk, min_dur);
        r.first_play = fp;
        if let Some((fp, &i)) = fp.and_then(|n| Some((n, rk.by_num.get(&n)?))) {
            let how = if reach.certain.contains(&fp) { "whatever the player's state" } else { "one of the ways through the program" };
            let f = &mut rk.feats[i];
            f.c.note(
                "firstPlay",
                w.first_play,
                Flag::FIRST_PLAY | Flag::MENU_TARGET,
                format!("first play leads to it, {how} (a static reading of the disc's HDMV program)"),
            );
            f.nav = f.nav.max(3);
        }
        for n in intros {
            let i = rk.by_num[&n];
            rk.feats[i].c.note("intro", 0.0, Flag::INTRO, "first play passes through it on the way".to_string());
        }
        if reach.unknown > 0 {
            r.warnings.push(format!(
                "First play names {} through registers whose value can't be read without running the disc; those were left out.",
                plural_word(reach.unknown as usize, "target", "targets")
            ));
        }
        if reach.incomplete {
            r.warnings.push(
                "The disc's program is larger than the static reading follows; what it leads to past that point was left out.".into(),
            );
        }
    }
    if !ix.titles.is_empty() && !t1_bdj {
        let reach = d.title_reach(1);
        if reach.playlists.len() <= MAX_TITLE_CHOICE {
            let (t1, _) = reach_target(&reach, rk, min_dur);
            r.title_one = t1;
            if let Some(&i) = t1.and_then(|n| rk.by_num.get(&n)) {
                let f = &mut rk.feats[i];
                if f.c.flags.has(Flag::FIRST_PLAY) {
                    f.c.note("titleOne", 0.0, Flag::TITLE_ONE, "title 1 leads to it as well".to_string());
                } else {
                    f.c.note(
                        "titleOne",
                        w.title_one,
                        Flag::TITLE_ONE | Flag::MENU_TARGET,
                        "title 1 leads to it (a static reading of the disc's HDMV program)".to_string(),
                    );
                    f.nav = f.nav.max(2);
                }
            }
        }
    }
    let mut refs: BTreeMap<i32, usize> = BTreeMap::new();
    let (mut wide, mut cut) = (0usize, 0usize);
    let mut title_work = 2 * MAX_ABS_WORK; // for all the titles together
    for (i, t) in ix.titles.iter().enumerate() {
        if t.object.kind != ObjectKind::Hdmv || i >= 1000 {
            continue;
        }
        let reach = d.static_reach_within(&t.object, false, ReachStart::Unknown, &mut title_work);
        if reach.incomplete {
            cut += 1;
        }
        if reach.playlists.len() > MAX_TITLE_CHOICE {
            wide += 1;
            continue;
        }
        for &n in &reach.playlists {
            *refs.entry(n).or_default() += 1;
        }
    }
    if cut > 0 {
        r.program.incomplete = true;
        r.warnings.push(format!(
            "The programs of {} are larger than the static reading follows; what they lead to past that point was left out.",
            plural_word(cut, "title", "titles")
        ));
    }
    if wide > 0 {
        r.warnings.push(format!(
            "The programs of {} could each play more than {MAX_TITLE_CHOICE} playlists, chosen by a register: that points at none of them, and they were not counted.",
            plural_word(wide, "title", "titles")
        ));
    }
    for (&n, &k) in &refs {
        if let Some(&i) = rk.by_num.get(&n) {
            let f = &mut rk.feats[i];
            if !f.c.flags.has(Flag::FIRST_PLAY) && !f.c.flags.has(Flag::TITLE_ONE) {
                f.c.note(
                    "menuReference",
                    w.menu_reference,
                    Flag::MENU_TARGET,
                    format!("the programs of {} play it", plural_word(k, "title", "titles")),
                );
                f.nav = f.nav.max(1);
            }
        }
    }
    if !r.bdj {
        return;
    }
    let mut listed: BTreeSet<i32> = BTreeSet::new();
    let first_title = ix.titles.first().map(|t| &t.object);
    for o in [Some(&ix.first_play), first_title].into_iter().flatten() {
        if o.kind != ObjectKind::Bdj || d.source.is_none() {
            continue;
        }
        if let Ok(bo) = d.bdj_object(&o.bdj_name)
            && !bo.playlists.is_empty()
            && bo.playlists.len() <= MAX_BDJ_LISTED
        {
            listed.extend(bo.playlists.iter().copied());
        }
    }
    for n in listed {
        if let Some(&i) = rk.by_num.get(&n) {
            let f = &mut rk.feats[i];
            f.c.note(
                "bdjListed",
                w.bdj_listed,
                Flag::MENU_TARGET,
                "the BD-J object of first play or title 1 lists it among the few playlists its Java program may play".to_string(),
            );
            f.nav = f.nav.max(1);
        }
    }
    let mut named = 0;
    if !opt.no_bdj
        && let Some(h) = d.bdj_static_hints()
    {
        r.program.bdj_classes = h.classes;
        // A number is only evidence when the program pushes few long playlists' numbers: on a disc
        // of decoys numbered 1 to 500, every small constant "names" one.
        let mut long_numbered = 0;
        for x in &h.hints {
            if let Some(f) = rk.get(x.playlist)
                && x.numbers > 0
                && x.locators == 0
                && x.names == 0
                && f.eligible
                && f.c.distinct >= min_dur
            {
                long_numbered += 1;
            }
        }
        for x in &h.hints {
            let Some(&i) = rk.by_num.get(&x.playlist) else { continue };
            let f = &mut rk.feats[i];
            if x.locators > 0 {
                f.c.note(
                    "bdjLocator",
                    w.bdj_locator,
                    Flag::BDJ_TARGET | Flag::MENU_TARGET,
                    "the disc's Java program has a locator or file name for it (read from its class files, not run)".to_string(),
                );
                f.nav = f.nav.max(2);
                named += 1;
            } else if x.names > 0 {
                f.c.note(
                    "bdjName",
                    w.bdj_name,
                    Flag::BDJ_TARGET | Flag::MENU_TARGET,
                    "the disc's Java program has its number as a five-digit string (read from its class files, not run)".to_string(),
                );
                f.nav = f.nav.max(2);
                named += 1;
            } else if x.numbers > 0 && x.playlist >= 10 && long_numbered <= 3 && f.eligible && f.c.distinct >= min_dur {
                f.c.note(
                    "bdjNumber",
                    w.bdj_number,
                    Flag::BDJ_TARGET,
                    "the disc's Java program pushes its number as a constant, and few other long playlists' (read from its class files, not run)".to_string(),
                );
                f.nav = f.nav.max(1);
                named += 1;
            }
        }
        if h.incomplete {
            r.warnings.push("The disc's Java program is larger than the static reading goes through; some of it was not read.".into());
        }
    }
    r.program.bdj_named = named;
    if named > 0 {
        r.warnings.push(format!(
            "First play or title 1 is a BD-J (Java) program, which this engine doesn't run for ranking: its class files were read for the playlists they name ({named} found), and the playlists' structure decided the rest."
        ));
    } else {
        r.warnings.push("First play or title 1 is a BD-J (Java) program, which this engine doesn't run: the playlists were ranked by their structure alone.".into());
    }
}

/// Compares stream counts and sizes among the playlists long enough to matter.
fn stream_signals(feats: &mut [Feat], w: &Weights) {
    let longest = longest_eligible(feats);
    let long: Vec<usize> =
        (0..feats.len()).filter(|&i| feats[i].eligible && feats[i].video && feats[i].c.distinct >= longest * 0.5).collect();
    if long.len() < 2 {
        return;
    }
    let (mut max_a, mut min_a, mut max_s, mut min_s) = (-1, 1 << 30, -1, 1 << 30);
    let (mut big, mut small) = (-1i64, 1i64 << 62);
    for &i in &long {
        let c = &feats[i].c;
        max_a = max_a.max(c.audio);
        min_a = min_a.min(c.audio);
        max_s = max_s.max(c.subtitles);
        min_s = min_s.min(c.subtitles);
        big = big.max(c.size);
        small = small.min(c.size);
    }
    for &i in &long {
        let c = &mut feats[i].c;
        if max_a != min_a && c.audio == max_a {
            let langs = c.languages.join(", ");
            c.note("audioStreams", w.audio_match, Flag(0), format!("has the most audio streams of the long playlists ({max_a}: {langs})"));
        }
        if max_s != min_s && c.subtitles == max_s {
            c.note("subtitleStreams", w.subtitle_match, Flag(0), format!("has the most subtitle streams of the long playlists ({max_s})"));
        }
        if big != small && big > 0 && c.size == big {
            c.note("largestSize", w.largest_size, Flag(0), format!("its clips hold the most video ({})", size_text(big)));
        }
    }
}

/// Says the structure gives the playlist away as a decoy.
pub(crate) fn is_decoy(f: &Feat) -> bool {
    let c = &f.c;
    if is_menu(f) {
        return false;
    }
    if c.flags.any(Flag::SHUFFLED | Flag::SEGMENT_SPAM | Flag::MISSING_CLIP | Flag::ZERO_SIZE) {
        return true;
    }
    if f.past_end > 0 {
        return true;
    }
    if f.valid > 0.0 && 1.0 - c.distinct / f.valid >= 0.5 {
        return true;
    }
    // Going back inside a clip at two joins or more, and at a quarter of them: the clip's parts
    // are being played out of their own order.
    f.rewinds >= 2 && f.rewinds * 4 >= f.joins
}

/// The most distinct video a menu's background has.
pub(crate) const MAX_MENU_SEC: f64 = 10.0 * 60.0;

/// Says the playlist is what plays behind a menu: it carries menu graphics and has little video of
/// its own. Discs loop such a playlist by naming one short clip many times over, which is what a
/// decoy that repeats its clips looks like too; the graphics and the length tell them apart, as a
/// decoy has to pass for the film.
pub(crate) fn is_menu(f: &Feat) -> bool {
    f.graphics && f.c.distinct < MAX_MENU_SEC
}

/// Moves to the front the cut of the top playlist's film that the disc's own program plays, when
/// the top one is another cut of it that only won on length. A film with a theatrical and an
/// extended cut has both as clean playlists sharing most clips; the one first play or title 1
/// leads to is the disc's own choice, and the other is listed as an edition.
fn prefer_program_cut(rk: &mut Rk, tiers: &[u8]) {
    let top = rk.order[0];
    if tiers[top] != 0 || rk.feats[top].nav >= 2 {
        return;
    }
    let top_times = crate::episodes::clip_times(&rk.feats[top]);
    for i in 1..rk.order.len().min(64) {
        let fi = rk.order[i];
        let f = &rk.feats[fi];
        if tiers[fi] != 0 || f.nav < 2 || f.back > 0 || f.c.distinct < rk.feats[top].c.distinct * 0.5 {
            continue;
        }
        let mut shared = 0.0;
        for (clip, t) in crate::episodes::clip_times(f) {
            shared += t.min(top_times.get(&clip).copied().unwrap_or(0.0));
        }
        if shared < 0.5 * f.c.distinct.min(rk.feats[top].c.distinct) {
            continue;
        }
        let top_num = rk.feats[top].c.playlist_num;
        rk.feats[fi].c.note(
            "programCut",
            0.0,
            Flag(0),
            format!("a cut of the same film as playlist {top_num:05}, which is longer; this is the one the disc's program plays"),
        );
        rk.order[..=i].rotate_right(1);
        return;
    }
}

impl Disc {
    /// Scores every playlist, the pick first, then best first.
    pub fn rank_playlists(&self) -> Vec<Candidate> {
        self.analyze(&RankOptions::default()).candidates
    }

    /// Words the ranking for people: the pick, why, and warnings.
    pub fn explain(&self) -> String {
        self.analyze(&RankOptions::default()).explain()
    }

    /// Lists the episodes of a TV disc in viewing order; empty when the disc doesn't look like
    /// one.
    pub fn episodes(&self) -> Vec<Episode> {
        self.analyze(&RankOptions::default()).episodes
    }

    /// Finds the feature with the playlist ranking engine (heuristics.rs): distinct, readable
    /// video counts most, because longest is what some discs try to defeat: copy-protection
    /// schemes add hundreds of playlists that loop a clip, name clips that are not there or are
    /// empty, run past a clip's end, or shuffle the real film's clips into nonsense. Those are
    /// scored down or ruled out; among the rest the one the disc's program leads to, the one
    /// whose clips follow on from each other, and the one with even chapters gain. A disc with no
    /// video at all (a music disc) picks by sound. The answer is worked out once per opened disc.
    pub fn main_playlist(&self) -> Option<&Arc<Playlist>> {
        let m = self.main.get_or_init(|| self.analyze(&RankOptions::default()).main);
        m.and_then(|n| self.playlists.get(&n))
    }

    /// Scores and classifies every playlist. Its cost grows with the number of play items on the
    /// disc, not with the square of the number of playlists: playlists are compared through
    /// hashes of their segments, and against a fixed number of reference playlists.
    pub fn analyze(&self, opt: &RankOptions) -> Ranking {
        let mut r = Ranking::default();
        if self.playlists.is_empty() {
            r.warnings.push("The disc has no playlist.".into());
            return r;
        }
        let w = opt.weights.unwrap_or(DEFAULT_WEIGHTS);
        let sizes: &HashMap<String, i64> = match &opt.clip_sizes {
            Some(m) => m,
            None => self.clip_file_sizes(),
        };
        let offsets = match &opt.clip_offsets {
            Some(m) => Some(m),
            None if opt.clip_sizes.is_none() && self.source.is_some() => self.clip_offsets(),
            None => None,
        };
        let order_of = offsets.and_then(clip_order);
        // The clip names the playlists use, in name order.
        let mut names: Vec<&str> = {
            let mut seen: FxSet<&str> = FxSet::default();
            for pl in self.playlists.values() {
                for it in &pl.items {
                    seen.insert(it.clip.as_str());
                }
            }
            seen.into_iter().collect()
        };
        names.sort_unstable();
        let index: FxMap<&str, u32> = names.iter().enumerate().map(|(i, n)| (*n, i as u32)).collect();
        let ctx = RankCtx {
            d: self,
            clips: names.iter().map(|n| self.clips.get(*n)).collect(),
            sizes: names.iter().map(|n| sizes.get(*n).copied()).collect(),
            rank_of: order_of.map(|m| names.iter().map(|n| m.get(*n).copied()).collect()),
            names: names.clone(),
            index,
        };
        let feats: Vec<Feat> = self.playlists.values().map(|pl| ctx.measure(pl)).collect();
        let by_num: FxMap<i32, usize> = feats.iter().enumerate().map(|(i, f)| (f.c.playlist_num, i)).collect();
        let mut rk = Rk { order: (0..feats.len()).collect(), feats, by_num, names };
        for f in &mut rk.feats {
            score_playlist(f, &w);
        }
        program_signals(self, &mut r, &mut rk, &w, opt);
        cross_playlist(&mut r, &mut rk.feats, &w);
        stream_signals(&mut rk.feats, &w);

        let tier = |f: &Feat| -> u8 {
            let t = if !f.eligible {
                return if f.partial { 8 } else { 9 };
            } else if f.video {
                0
            } else if f.audio {
                2
            } else {
                return 9;
            };
            t + u8::from(is_decoy(f))
        };
        let tiers: Vec<u8> = rk.feats.iter().map(tier).collect();
        {
            let feats = &rk.feats;
            rk.order.sort_by(|&i, &j| {
                let (a, b) = (&feats[i].c, &feats[j].c);
                tiers[i]
                    .cmp(&tiers[j])
                    .then_with(|| b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal))
                    .then_with(|| b.distinct.partial_cmp(&a.distinct).unwrap_or(Ordering::Equal))
                    .then_with(|| b.duration.partial_cmp(&a.duration).unwrap_or(Ordering::Equal))
                    .then_with(|| a.playlist_num.cmp(&b.playlist_num))
            });
        }
        prefer_program_cut(&mut rk, &tiers);
        let top = rk.order[0];
        if tiers[top] < 9 {
            rk.feats[top].c.flags |= Flag::MAIN;
            let main = rk.feats[top].c.playlist_num;
            r.main = Some(main);
            if tiers[top] == 8 {
                r.warnings.push(format!(
                    "No playlist reads as a whole: playlist {main:05} was picked as the one with the most video that does read, and parts of it will not play."
                ));
            }
        }
        detect_episodes(&mut r, &mut rk);
        detect_editions(&mut r, &mut rk);
        classify(&mut r, &mut rk);
        split_play_all(&mut r, &rk);
        if let Some(m) = rk.get(r.main) {
            r.chapters = m.pl.chapters().unwrap_or_default();
            r.stereo3d = m.c.flags.has(Flag::STEREO_3D);
            r.uhd = m.c.flags.has(Flag::UHD);
            r.hdr = hdr_name(&m.pl).to_string();
        }
        r.movie_only = self.movie_only;
        if opt.clip_sizes.is_none() && self.source.is_some() {
            for x in self.consistency() {
                if x.kind == "more" {
                    continue;
                }
                *r.inconsistencies.entry(x.kind.clone()).or_default() += 1;
            }
        }
        crate::episodes::compare_second_opinion(&mut r, self, &rk, opt.second_opinion.as_ref());
        crate::episodes::warn(&mut r, &rk);
        crate::episodes::confidence(&mut r, &rk);
        r.candidates = rk.order.iter().map(|&i| std::mem::take(&mut rk.feats[i].c)).collect();
        r
    }
}
