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

/// How many subtitle pictures are kept for a player to ask for; past this the oldest go, one for each new one.
const MAX_SUB_PICS: usize = 3000;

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
            let Some(st) = usize::try_from(n).ok().and_then(|n| it.pg.get(n)) else { continue };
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
            let win = self.disc.subtitles_in(&clip, st.pid, stc, from_pts, to_pts)?;
            for (k, sub) in win.subtitles.iter().enumerate() {
                let start = clip_base + f64::from(sub.start) / 45000.0;
                let mut stop = start + 5.0;
                if sub.end > sub.start {
                    stop = clip_base + f64::from(sub.end) / 45000.0;
                } else if let Some(next) = win.subtitles.get(k + 1) {
                    stop = clip_base + f64::from(next.start) / 45000.0;
                }
                stop = stop.min(pi.start + pi.duration);
                if stop < from || start > to {
                    continue;
                }
                let id = format!("{clip}-{:x}-{}-{k}", st.pid, sub.start);
                keep(&mut self.sub_pics, &mut self.sub_order, id.clone(), sub.image.clone(), MAX_SUB_PICS);
                out.push(SubEvent {
                    start,
                    end: stop,
                    x: sub.x,
                    y: sub.y,
                    w: sub.image.rect.dx(),
                    h: sub.image.rect.dy(),
                    forced: sub.forced,
                    pic: id,
                    ..SubEvent::default()
                });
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

/// Keeps a subtitle picture for the player; past `max` the oldest kept goes, so the pictures of what is playing
/// now are always there.
fn keep<P>(pics: &mut HashMap<String, P>, order: &mut VecDeque<String>, id: String, pic: P, max: usize) {
    if pics.insert(id.clone(), pic).is_none() {
        order.push_back(id);
    }
    while pics.len() > max {
        let Some(old) = order.pop_front() else { break };
        pics.remove(&old);
    }
}

#[cfg(test)]
mod keep_tests {
    use super::*;

    /// Past the limit the oldest pictures go, one at a time: the newest are all still there.
    #[test]
    fn the_oldest_subtitle_pictures_go_first() {
        let (mut pics, mut order) = (HashMap::new(), VecDeque::new());
        for n in 0..MAX_SUB_PICS + 10 {
            keep(&mut pics, &mut order, format!("p{n}"), n, MAX_SUB_PICS);
        }
        assert_eq!((pics.len(), order.len()), (MAX_SUB_PICS, MAX_SUB_PICS));
        assert!(!pics.contains_key("p0") && !pics.contains_key("p9"), "the oldest went");
        assert!(pics.contains_key("p10") && pics.contains_key(&format!("p{}", MAX_SUB_PICS + 9)), "the newest stayed");
        keep(&mut pics, &mut order, "p10".into(), 0, MAX_SUB_PICS);
        assert_eq!(order.len(), MAX_SUB_PICS, "a picture kept again isn't counted twice");
    }
}
