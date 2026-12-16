// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Chapters of a playlist. A playlist's marks name a play item and a time in that item's clip; a
//! viewer wants "chapter 7 starts 41 minutes in". The mapping is the sum of the play items before
//! the mark's item plus how far into its own item the mark lies.

use crate::bytes::ticks45;
use crate::mpls::Playlist;
use serde::{Deserialize, Serialize};

/// One chapter of a playlist, in playing order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    /// 1-based.
    pub number: i32,
    /// The index of the entry mark in `Playlist::marks`, which is what PLAY_PL_PM and LINK_MK name.
    pub mark: usize,
    /// The play item the chapter starts in.
    pub item: usize,
    /// The item's clip.
    pub clip: String,
    /// The start in the clip's own time base (45 kHz), as the mark gives it, moved inside the
    /// play item if the mark lay outside.
    #[serde(rename = "clipTime")]
    pub clip_time: u32,
    /// The start in seconds of the playlist's playing time.
    #[serde(rename = "startSec")]
    pub start: f64,
    /// The length in seconds of the playlist's playing time.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// The mark's time lay outside its play item and was moved to the item's start or end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjusted: bool,
}

impl Playlist {
    /// Maps the playlist's entry marks onto its playing time. Link points (mark type 2) are not
    /// chapters. A mark naming a play item that does not exist is left out; a mark whose time
    /// lies outside its item is moved to the item's nearer end; marks are put in playing order,
    /// and two at the same instant count once. The last chapter runs to the end of the playlist.
    /// `None` when the playlist has no usable entry mark.
    pub fn chapters(&self) -> Option<Vec<Chapter>> {
        if self.items.is_empty() {
            return None;
        }
        let mut starts = vec![0.0f64; self.items.len() + 1];
        for (i, it) in self.items.iter().enumerate() {
            starts[i + 1] = starts[i] + it.duration();
        }
        let total = starts[self.items.len()];
        let mut out: Vec<Chapter> = Vec::new();
        for (i, m) in self.marks.iter().enumerate() {
            if m.type_ != 1 || m.item >= self.items.len() {
                continue;
            }
            let it = &self.items[m.item];
            let mut c = Chapter { mark: i, item: m.item, clip: it.clip.clone(), clip_time: m.time, ..Default::default() };
            if m.time < it.in_ {
                c.clip_time = it.in_;
                c.adjusted = true;
            } else if it.out > it.in_ && m.time > it.out {
                c.clip_time = it.out;
                c.adjusted = true;
            }
            c.start = starts[m.item];
            if c.clip_time > it.in_ {
                c.start += ticks45(c.clip_time - it.in_);
            }
            out.push(c);
        }
        out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        let mut kept: Vec<Chapter> = Vec::new();
        for c in out {
            // A chapter that would start at the very end plays nothing.
            if let Some(last) = kept.last() {
                if c.start - last.start < 0.001 {
                    continue;
                }
            }
            if total > 0.0 && c.start >= total && !kept.is_empty() {
                continue;
            }
            kept.push(c);
        }
        for i in 0..kept.len() {
            kept[i].number = i32::try_from(i + 1).unwrap_or(i32::MAX);
            let end = if i + 1 < kept.len() { kept[i + 1].start } else { total };
            if end > kept[i].start {
                kept[i].duration = end - kept[i].start;
            }
        }
        if kept.is_empty() { None } else { Some(kept) }
    }

    /// Counts entry marks that name no play item, and those whose time lies more than a second
    /// outside their item.
    pub(crate) fn chapter_faults(&self) -> (usize, usize) {
        let (mut no_item, mut outside) = (0, 0);
        for m in &self.marks {
            if m.type_ != 1 {
                continue;
            }
            let Some(it) = self.items.get(m.item) else {
                no_item += 1;
                continue;
            };
            if u64::from(m.time) + 45000 < u64::from(it.in_) || (it.out > it.in_ && u64::from(m.time) > u64::from(it.out) + 45000) {
                outside += 1;
            }
        }
        (no_item, outside)
    }
}
