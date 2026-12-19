// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Cross-checks between the three things that describe the same video: a playlist (which clip,
//! from when to when), the clip information (how long the clip is, how many packets, where its
//! entry points are) and the stream file itself (how many bytes are really there). A 1:1 copy
//! agrees on all three. A copy that was cut short, a disc with decoy playlists and a damaged
//! structure each disagree in their own way, and the ranking and the diagnoser both want to know
//! which.

use crate::bytes::ticks45;
use crate::clpi::Clip;
use crate::open::Disc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// One disagreement between a disc's structures.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inconsistency {
    /// `error` when something cannot play as written, `warn` when it plays but not as the disc
    /// describes, `info` for oddities.
    pub severity: String,
    /// Names the check: clipMissing, streamMissing, streamEmpty, streamShort, streamLong,
    /// streamUnaligned, timesOutside, emptyItem, stcOrder, entryPastEnd, bitrate, markNoItem,
    /// markOutside, angleMissing, subClipMissing.
    pub kind: String,
    /// -1 when it is about a clip alone.
    pub playlist: i32,
    /// The clip, if one is named.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub clip: String,
    /// In words.
    pub what: String,
    /// For streamShort: how much of the clip the bytes that are there can play, by the clip's
    /// entry-point map. 0 when it cannot be told.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub playable_sec: f64,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// The most disagreements listed for one disc: a damaged copy can disagree in every one of thousands of
/// playlists, and a report shows the first few; the rest add nothing but memory.
const MAX_INCONSISTENCIES: usize = 1000;

/// What the stream file says about a clip, against its information file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipState {
    /// No size known.
    Unknown,
    /// Whole.
    Whole,
    /// No file.
    FileMissing,
    /// An empty file.
    FileEmpty,
    /// Under 98% of the bytes its information counts.
    FileShort,
}

/// Says what a stream file's size makes of a clip. `size` -1 is no file.
pub(crate) fn clip_file_state(c: Option<&Clip>, size: i64, known: bool) -> ClipState {
    if !known {
        ClipState::Unknown
    } else if size < 0 {
        ClipState::FileMissing
    } else if size == 0 {
        ClipState::FileEmpty
    } else if c.is_some_and(|c| c.packets > 0 && size < c.size() / 100 * 98) {
        ClipState::FileShort
    } else {
        ClipState::Whole
    }
}

/// A duration as `h:mm:ss`, rounded to the second.
pub(crate) fn fmt_dur(sec: f64) -> String {
    let sec = if sec < 0.0 || sec.is_nan() || sec.is_infinite() { 0.0 } else { sec };
    let s = (sec + 0.5) as i64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// A size in bytes as a short phrase.
pub(crate) fn size_text(n: i64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1u64 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.1} KB", n as f64 / (1u64 << 10) as f64)
    } else {
        format!("{n} bytes")
    }
}

/// Where a clip's time base begins (45 kHz).
pub(crate) fn clip_start(c: &Clip, stc: i32) -> Option<u32> {
    c.stc.iter().find(|s| s.id == stc).or_else(|| c.stc.first()).map(|s| s.start)
}

impl Clip {
    /// Says how much of a clip a stream file of the given size can play: the time of the last
    /// entry point that lies inside the file, measured from the clip's start. `None` when the
    /// clip has no entry-point map to tell by.
    pub fn playable_seconds(&self, size: i64) -> Option<f64> {
        if self.ep_maps.is_empty() || self.stc.is_empty() {
            return None;
        }
        let mut entries = &self.ep_maps[0].entries;
        let pid = self.video_pid();
        if pid != 0 {
            for m in &self.ep_maps {
                if m.pid == pid {
                    entries = &m.entries;
                }
            }
        }
        if entries.is_empty() {
            return None;
        }
        let last = entries.partition_point(|e| i64::from(e.spn) * 192 < size);
        if last == 0 {
            return Some(0.0);
        }
        // Time played before the time base the last entry lies in, plus the stretch inside it.
        let e = entries[last - 1];
        let mut sec = 0.0;
        for (i, s) in self.stc.iter().enumerate() {
            let to = self.stc.get(i + 1).map_or(self.packets, |n| n.start_spn);
            if (e.spn >= s.start_spn && e.spn < to) || i == self.stc.len() - 1 {
                if e.pts > s.start {
                    sec += ticks45(e.pts.min(s.end).wrapping_sub(s.start));
                }
                break;
            }
            if s.end > s.start {
                sec += ticks45(s.end - s.start);
            }
        }
        Some(sec)
    }
}

impl Disc {
    /// Lists where the disc's playlists, clip information and stream files disagree, the most
    /// serious first. It reads structure and file sizes only, never stream content. Worked out
    /// once per opened disc; at most a thousand entries are kept.
    pub fn consistency(&self) -> &[Inconsistency] {
        self.cons.get_or_init(|| self.compute_consistency(self.clip_file_sizes()))
    }

    fn compute_consistency(&self, sizes: &HashMap<String, i64>) -> Vec<Inconsistency> {
        let mut out: Vec<Inconsistency> = Vec::new();
        let mut dropped = 0usize;
        let mut add = |out: &mut Vec<Inconsistency>, sev: &str, kind: &str, pl: i32, clip: &str, what: String| -> Option<usize> {
            if out.len() >= MAX_INCONSISTENCIES {
                dropped += 1;
                return None;
            }
            out.push(Inconsistency { severity: sev.into(), kind: kind.into(), playlist: pl, clip: clip.into(), what, playable_sec: 0.0 });
            Some(out.len() - 1)
        };
        // Which clips anything plays: a stray clip nothing names matters less.
        let mut used: BTreeSet<&str> = BTreeSet::new();
        for pl in self.playlists.values() {
            for it in &pl.items {
                for a in &it.angles {
                    used.insert(&a.clip);
                }
            }
        }
        for (n, c) in &self.clips {
            let known = sizes.contains_key(n);
            let size = sizes.get(n).copied().unwrap_or(0);
            let sev = if used.contains(n.as_str()) { "warn" } else { "info" };
            match clip_file_state(Some(c), size, known) {
                ClipState::FileMissing => {
                    add(&mut out, sev, "streamMissing", -1, n, format!("clip {n} has information but no stream file"));
                }
                ClipState::FileEmpty => {
                    add(&mut out, sev, "streamEmpty", -1, n, format!("clip {n}'s stream file is empty"));
                }
                ClipState::FileShort => {
                    let what =
                        format!("clip {n}'s stream file has {} of the {} its information counts", size_text(size), size_text(c.size()));
                    if let Some(x) = add(&mut out, sev, "streamShort", -1, n, what)
                        && let Some(sec) = c.playable_seconds(size)
                    {
                        out[x].playable_sec = sec;
                        out[x].what += &format!(": about {} of its {} can play", fmt_dur(sec), fmt_dur(c.duration()));
                    }
                }
                ClipState::Whole => {
                    if c.packets > 0 && size > c.size() + 192 * 32 {
                        add(
                            &mut out,
                            "info",
                            "streamLong",
                            -1,
                            n,
                            format!(
                                "clip {n}'s stream file is {}, more than the {} its information counts",
                                size_text(size),
                                size_text(c.size())
                            ),
                        );
                    }
                    if size % 192 != 0 {
                        add(
                            &mut out,
                            "info",
                            "streamUnaligned",
                            -1,
                            n,
                            format!("clip {n}'s stream file is not a whole number of 192-byte packets"),
                        );
                    }
                }
                ClipState::Unknown => {}
            }
            for (i, s) in c.stc.iter().enumerate() {
                if s.end <= s.start {
                    add(&mut out, "warn", "stcOrder", -1, n, format!("clip {n}'s time base {} ends before it starts", s.id));
                }
                if (i > 0 && s.start_spn < c.stc[i - 1].start_spn) || (c.packets > 0 && s.start_spn > c.packets) {
                    add(
                        &mut out,
                        "warn",
                        "stcOrder",
                        -1,
                        n,
                        format!("clip {n}'s time base {} starts at a packet out of order or past the clip's end", s.id),
                    );
                }
            }
            for m in &c.ep_maps {
                if let Some(last) = m.entries.last()
                    && c.packets > 0
                    && last.spn >= c.packets
                {
                    add(
                        &mut out,
                        "warn",
                        "entryPastEnd",
                        -1,
                        n,
                        format!("clip {n}'s entry-point map for PID 0x{:04x} runs past the clip's last packet", m.pid),
                    );
                    break;
                }
            }
            // A Blu-ray stream is at most 48 Mbit/s, an Ultra HD one about 128; video under 50
            // kbit/s is no video.
            let dur = c.duration();
            if dur >= 10.0 && c.packets > 0 && c.application_type <= 1 {
                let mbit = c.size() as f64 * 8.0 / dur / 1e6;
                if !(0.05..=160.0).contains(&mbit) {
                    add(
                        &mut out,
                        "info",
                        "bitrate",
                        -1,
                        n,
                        format!("clip {n} would average {mbit:.2} Mbit/s over its {}, which no disc's video does", fmt_dur(dur)),
                    );
                }
            }
        }
        for pl in self.playlists.values() {
            let mut per_list = 0;
            let mut note = |out: &mut Vec<Inconsistency>, sev: &str, kind: &str, clip: &str, what: String| {
                per_list += 1;
                if per_list <= 4 {
                    // a decoy names hundreds; four say it
                    add(out, sev, kind, pl.number, clip, what);
                }
            };
            for (i, it) in pl.items.iter().enumerate() {
                let c = self.clips.get(&it.clip);
                if c.is_none() && !self.clips.is_empty() {
                    note(
                        &mut out,
                        "error",
                        "clipMissing",
                        &it.clip,
                        format!("playlist {:05}, item {i}: clip {} has no information file", pl.number, it.clip),
                    );
                } else if it.out <= it.in_ {
                    note(&mut out, "warn", "emptyItem", &it.clip, format!("playlist {:05}, item {i} ends before it starts", pl.number));
                } else if let Some(c) = c {
                    let end = c.end_pts(it.stc_id);
                    let st = clip_start(c, it.stc_id);
                    if end > 0 && u64::from(it.out) > u64::from(end) + 45000 {
                        note(
                            &mut out,
                            "error",
                            "timesOutside",
                            &it.clip,
                            format!(
                                "playlist {:05}, item {i} plays clip {} to {}, past its end at {}",
                                pl.number,
                                it.clip,
                                fmt_dur(ticks45(it.out)),
                                fmt_dur(ticks45(end))
                            ),
                        );
                    } else if st.is_some_and(|st| u64::from(it.in_) + 45000 < u64::from(st)) {
                        note(
                            &mut out,
                            "warn",
                            "timesOutside",
                            &it.clip,
                            format!("playlist {:05}, item {i} starts clip {} before its time base begins", pl.number, it.clip),
                        );
                    }
                }
                for (k, a) in it.angles.iter().enumerate().skip(1) {
                    if !self.clips.is_empty() && !self.clips.contains_key(&a.clip) {
                        note(
                            &mut out,
                            "warn",
                            "angleMissing",
                            &a.clip,
                            format!("playlist {:05}, item {i}: angle {}'s clip {} has no information file", pl.number, k + 1, a.clip),
                        );
                    }
                }
            }
            for sps in [&pl.sub_paths, &pl.ext_sub_paths] {
                for sp in sps.iter() {
                    for si in &sp.items {
                        if !self.clips.is_empty() && !si.clip.is_empty() && !self.clips.contains_key(&si.clip) {
                            note(
                                &mut out,
                                "warn",
                                "subClipMissing",
                                &si.clip,
                                format!("playlist {:05}: a sub-path names clip {}, which has no information file", pl.number, si.clip),
                            );
                        }
                    }
                }
            }
            let (no_item, outside) = pl.chapter_faults();
            if no_item > 0 {
                note(
                    &mut out,
                    "warn",
                    "markNoItem",
                    "",
                    format!("playlist {:05}: {no_item} chapter marks name play items it does not have", pl.number),
                );
            } else if outside > 0 {
                note(
                    &mut out,
                    "info",
                    "markOutside",
                    "",
                    format!("playlist {:05}: {outside} chapter marks lie outside their play item and were moved to its edge", pl.number),
                );
            }
        }
        let rank = |s: &str| match s {
            "error" => 0,
            "warn" => 1,
            _ => 2,
        };
        out.sort_by_key(|x| rank(&x.severity));
        if dropped > 0 {
            out.push(Inconsistency {
                severity: "info".into(),
                kind: "more".into(),
                playlist: -1,
                what: format!("{dropped} more inconsistencies were not listed"),
                ..Default::default()
            });
        }
        out
    }
}
