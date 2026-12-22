// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Subtitles kept outside the stream a player decodes: picture subtitles with their pictures as PNG,
//! and text subtitles with their words and style.

use std::collections::{HashMap, VecDeque};

use witty_disc_session::SubEvent;

use super::Core;
use super::layout::PlayedItem;
use crate::graphics::Rgba;
use crate::mpls::{Playlist, Stream, SubPlayItem};
use crate::{Error, Result};

/// How much of a disc's subtitle pictures is kept for a player to ask for, as PNGs; past this the
/// oldest go. A picture is some 10 KB, so this is hours of subtitles.
const MAX_SUB_BYTES: usize = 32 << 20;

/// The subtitle pictures a player may still ask for, by id, already PNGs: as pixels a film's would
/// take gigabytes.
#[derive(Default)]
pub(crate) struct SubPics {
    pics: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
    bytes: usize,
}

impl SubPics {
    /// Keeps a picture; past `most` bytes the oldest kept go, so the pictures of what is playing now
    /// are always there.
    fn keep(&mut self, id: String, png: Vec<u8>, most: usize) {
        self.bytes += png.len();
        match self.pics.insert(id.clone(), png) {
            Some(old) => self.bytes -= old.len(),
            None => self.order.push_back(id),
        }
        while self.bytes > most && self.order.len() > 1 {
            let Some(old) = self.order.pop_front() else { break };
            self.bytes -= self.pics.remove(&old).map_or(0, |p| p.len());
        }
    }

    /// A picture still kept.
    pub(crate) fn get(&self, id: &str) -> Option<&[u8]> {
        self.pics.get(id).map(Vec::as_slice)
    }
}

/// Finds the sub play item that goes with a main-path item.
fn sub_play_item<'a>(pl: &'a Playlist, st: &Stream, item: usize) -> Option<&'a SubPlayItem> {
    let items = &pl.sub_paths.get(st.sub_path)?.items;
    items.iter().find(|i| i.sync_item == item).or_else(|| items.first())
}

fn hex_color(c: Rgba) -> String {
    if c.a == 0 { String::new() } else { format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b) }
}

impl Core {
    /// The subtitle events (text subtitles and sub-paths) of stream `n` that overlap `[from, to]`
    /// seconds of playlist `ttn`.
    pub(crate) fn subtitle_events(&mut self, ttn: i64, n: i64, from: f64, to: f64) -> Result<Vec<SubEvent>> {
        let pl = i32::try_from(ttn).ok().and_then(|t| self.disc.playlist(t)).cloned().ok_or_else(|| Error::other("no such playlist"))?;
        let laid = match &self.playlist {
            Some(l) if std::sync::Arc::ptr_eq(&l.pl, &pl) => l.clone(),
            _ => self.layout(&pl, None),
        };
        let mut out = Vec::new();
        for pi in &laid.items {
            if pi.start + pi.duration < from || pi.start > to {
                continue;
            }
            let it = &pl.items[pi.item];
            let Some(st) = usize::try_from(n).ok().and_then(|n| it.subtitle(n)) else { continue };
            if st.coding == 0x92 {
                out.extend(self.text_events(&pl, pi, st, from, to));
                continue;
            }
            // A stream kept in a sub-path has its own clip and its own clock: its IN time meets the
            // main path at the sub play item's sync time.
            let (mut clip, mut stc) = (pi.clip.clone(), pi.stc);
            let mut clip_base = pi.start - f64::from(pi.start_pts) / 45000.0; // playlist seconds at the clip's time 0
            if st.entry_type != 1 {
                let Some(sp) = sub_play_item(&pl, st, pi.item) else { continue };
                clip = pl.sub_clip(st).to_string();
                stc = sp.stc_id;
                clip_base = pi.start + (f64::from(sp.sync_start) - f64::from(pi.start_pts) - f64::from(sp.in_)) / 45000.0;
            }
            let from_pts = ((from - clip_base).max(0.0) * 45000.0) as u32;
            // The window is capped at the play item's end.
            let end = to.min(pi.start + pi.duration);
            let to_pts = ((end - clip_base).max(0.0) * 45000.0) as u32;
            let mut win = self.disc.subtitles_made(&clip, st.pid, stc, from_pts, to_pts, |image| {
                (image.rect.dx(), image.rect.dy(), super::png::encode(&image).unwrap_or_default())
            })?;
            for k in 0..win.subtitles.len() {
                let next = win.subtitles.get(k + 1).map(|s| s.start);
                let sub = &mut win.subtitles[k];
                let start = clip_base + f64::from(sub.start) / 45000.0;
                let mut stop = start + 5.0;
                if sub.end > sub.start {
                    stop = clip_base + f64::from(sub.end) / 45000.0;
                } else if let Some(next) = next {
                    stop = clip_base + f64::from(next) / 45000.0;
                }
                stop = stop.min(pi.start + pi.duration);
                if stop < from || start > to {
                    continue;
                }
                let id = format!("{clip}-{:x}-{}-{k}", st.pid, sub.start);
                let (w, h, png) = std::mem::take(&mut sub.image);
                self.sub_pics.keep(id.clone(), png, MAX_SUB_BYTES);
                out.push(SubEvent { start, end: stop, x: sub.x, y: sub.y, w, h, forced: sub.forced, pic: id, ..SubEvent::default() });
            }
        }
        Ok(out)
    }

    /// Lists the dialogs of a text subtitle stream in a time window.
    fn text_events(&mut self, pl: &Playlist, pi: &PlayedItem, st: &Stream, from: f64, to: f64) -> Vec<SubEvent> {
        let Some(sp) = sub_play_item(pl, st, pi.item) else { return Vec::new() };
        let clip = pl.sub_clip(st).to_string();
        let key = format!("{clip}-{:x}", st.pid);
        if !self.text_cues.contains_key(&key) {
            let cues = self.disc.text_subtitles(&clip, st.pid, i64::from(st.char_code)).unwrap_or_default();
            self.text_cues.insert(key.clone(), cues);
        }
        let base = pi.start + (f64::from(sp.sync_start) - f64::from(pi.start_pts) - f64::from(sp.in_)) / 45000.0;
        let mut out = Vec::new();
        for c in &self.text_cues[&key] {
            let (start, stop) = (base + f64::from(c.start) / 45000.0, base + f64::from(c.end) / 45000.0);
            if stop < from || start > to || start > pi.start + pi.duration || c.text.is_empty() {
                continue;
            }
            let y = &c.style;
            out.push(SubEvent {
                start,
                end: stop,
                x: y.x,
                y: y.y,
                w: y.w,
                h: y.h,
                forced: c.forced,
                text: c.text.clone(),
                color: hex_color(y.color),
                size: y.font_size,
                halign: y.h_align,
                valign: y.v_align,
                bold: y.bold,
                italic: y.italic,
                outline: if y.outline { hex_color(y.outline_color) } else { String::new() },
                ..SubEvent::default()
            });
        }
        out
    }
}

#[cfg(test)]
mod keep_tests {
    use super::*;

    /// Past the limit the oldest pictures go: the newest are all still there.
    #[test]
    fn the_oldest_subtitle_pictures_go_first() {
        let mut p = SubPics::default();
        for n in 0..110 {
            p.keep(format!("p{n}"), vec![0; 10], 1000);
        }
        assert_eq!((p.pics.len(), p.order.len(), p.bytes), (100, 100, 1000));
        assert!(p.get("p0").is_none() && p.get("p9").is_none(), "the oldest went");
        assert!(p.get("p10").is_some() && p.get("p109").is_some(), "the newest stayed");
        p.keep("p10".into(), vec![0; 4], 1000);
        assert_eq!((p.order.len(), p.bytes), (100, 994), "a picture kept again isn't counted twice");
        p.keep("big".into(), vec![0; 5000], 1000);
        assert!(p.get("big").is_some() && p.pics.len() == 1, "the one being shown is always kept");
    }
}
