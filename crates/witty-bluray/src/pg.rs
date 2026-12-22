// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Presentation graphics: Blu-ray subtitles are pictures. A display set (PCS, windows, palette,
//! objects, END) shows one or more pictures at positions on screen from its time until the next
//! set, and a set with no pictures clears them. `subtitles` reads a window of a stream and
//! returns the pictures with their times, for a player to lay over the video.

use std::collections::HashMap;

use crate::Result;
use crate::graphics::{
    ColorMatrix, CompObject, Nrgba, Object, OdsAssembler, Palette, Rect, SEG_END, SEG_ODS, SEG_PCS, SEG_PDS, SEG_WDS, Window, draw,
    matrix_for, parse_comp_object, parse_pds, parse_windows, split_segments,
};
use crate::transfer::MAX_PICTURE_SIDE;

/// One subtitle picture and when it shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subtitle<P = Nrgba> {
    /// 45 kHz, in the clip's time base.
    pub start: u32,
    /// 45 kHz; 0 = until the next.
    pub end: u32,
    /// Left edge on the video frame.
    pub x: i64,
    /// Top edge on the video frame.
    pub y: i64,
    /// The picture, or what the reader made of it.
    pub image: P,
    /// The disc wants it shown even with subtitles off (a translation of on-screen text).
    pub forced: bool,
}

/// What `subtitles` returns: the pictures and the frame size they are placed on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleWindow<P = Nrgba> {
    /// Frame width.
    pub width: i64,
    /// Frame height.
    pub height: i64,
    /// The pictures.
    pub subtitles: Vec<Subtitle<P>>,
}

struct Pending {
    pts: u32,
    objects: Vec<CompObject>,
    palette: i64,
}

/// Decodes a PG stream between two times (45 kHz; `to` = 0 means the end). `read` is the stream's
/// reader, already started at the entry point at or before `from` (so a long movie is never
/// scanned whole) and ended at the time base's end; the caller binds that (see the port map's
/// `Disc::subtitles_in`). The read starts a little before `from`, since a picture is stored ahead
/// of the time it shows.
pub fn subtitles<R>(read: R, from: u32, to: u32) -> Result<SubtitleWindow>
where
    R: FnOnce(&mut dyn FnMut(&[u8], u64) -> bool) -> Result<()>,
{
    subtitles_as(read, from, to, |image| image)
}

/// `subtitles`, with each picture handed to `make` as soon as it is drawn and only what it answers
/// kept. A picture is megabytes of pixels and a window can hold hundreds, so a reader that wants
/// them small never has them all at once.
pub fn subtitles_as<R, P>(read: R, from: u32, to: u32, mut make: impl FnMut(Nrgba) -> P) -> Result<SubtitleWindow<P>>
where
    R: FnOnce(&mut dyn FnMut(&[u8], u64) -> bool) -> Result<()>,
{
    let mut w = SubtitleWindow { width: 0, height: 0, subtitles: Vec::new() };
    let mut palettes: HashMap<i64, Palette> = HashMap::new();
    let mut ods = OdsAssembler::new();
    let mut windows: Vec<Window> = Vec::new();
    let mut cur: Option<Pending> = None;
    let mut matrix = ColorMatrix::M709;
    // Whether the last display set left a picture open: its end is the next set's start.
    let mut last = false;
    let mut open_from = 0usize;
    let mut limit = u64::from(to);
    if limit > 0 {
        limit += 45000 * 30; // read on past the end so the last subtitle's end is known
    }
    read(&mut |payload: &[u8], pts90: u64| {
        let pts = (pts90 / 2) as u32;
        if limit > 0 && u64::from(pts) > limit && cur.is_none() {
            return false;
        }
        for s in split_segments(payload) {
            match s.typ {
                SEG_PCS => {
                    if s.data.len() < 11 {
                        continue;
                    }
                    w.width = i64::from(s.data[0]) << 8 | i64::from(s.data[1]);
                    w.height = i64::from(s.data[2]) << 8 | i64::from(s.data[3]);
                    matrix = matrix_for(w.height);
                    if s.data[7] & 0x80 != 0 {
                        // An epoch starts: nothing from the last one can be used again, so it need
                        // not be kept.
                        ods.forget();
                        palettes = HashMap::new();
                    }
                    let mut p = Pending { pts, palette: i64::from(s.data[9]), objects: Vec::new() };
                    let n = usize::from(s.data[10]);
                    let (mut i, mut off) = (0, 11);
                    while i < n && off < s.data.len() {
                        let (o, used) = parse_comp_object(&s.data[off..]);
                        p.objects.push(o);
                        off += used;
                        i += 1;
                    }
                    cur = Some(p);
                }
                SEG_WDS => windows = parse_windows(s.data),
                SEG_PDS => {
                    let (id, p) = parse_pds(s.data, matrix);
                    palettes.insert(id, p);
                }
                SEG_ODS => ods.feed(s.data),
                SEG_END => {
                    let Some(c) = cur.take() else { continue };
                    if last {
                        for sub in w.subtitles.iter_mut().skip(open_from) {
                            if sub.end == 0 {
                                sub.end = c.pts;
                            }
                        }
                    }
                    if !c.objects.is_empty() && c.pts >= from {
                        // Forced and ordinary text in one set are separate pictures: with
                        // subtitles off, only the forced one shows.
                        let first = w.subtitles.len();
                        for forced in [true, false] {
                            let part: Vec<CompObject> = c.objects.iter().copied().filter(|o| o.forced == forced).collect();
                            let pal = palettes.get(&c.palette).copied().unwrap_or_default();
                            if let Some(sub) = compose(&part, &windows, &pal, ods.pictures(), w.width, w.height) {
                                let Subtitle { end, x, y, image, forced, .. } = sub;
                                w.subtitles.push(Subtitle { start: c.pts, end, x, y, image: make(image), forced });
                            }
                        }
                        open_from = first;
                        last = w.subtitles.len() > first;
                    } else if c.objects.is_empty() {
                        last = false;
                    }
                    if to > 0 && c.pts > to {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    })?;
    Ok(w)
}

/// Draws a display set's objects into one picture covering them, each cut to its window: authors
/// wipe text on by growing a window.
pub(crate) fn compose(
    objs: &[CompObject],
    windows: &[Window],
    p: &Palette,
    pics: &HashMap<i64, Object>,
    fw: i64,
    fh: i64,
) -> Option<Subtitle> {
    let mut list: Vec<(CompObject, Rect)> = Vec::new();
    let mut bounds = Rect::default();
    let mut forced = false;
    for &(mut o) in objs {
        let Some(pic) = pics.get(&o.object) else { continue };
        if o.cw <= 0 || o.ch <= 0 {
            (o.cx, o.cy, o.cw, o.ch) = (0, 0, pic.width, pic.height);
        }
        let mut r = Rect::new(o.x, o.y, o.x + o.cw, o.y + o.ch);
        if let Some(w) = windows.iter().find(|w| w.id == o.window) {
            r = r.intersect(Rect::new(w.x, w.y, w.x + w.w, w.y + w.h));
        }
        if fw > 0 && fh > 0 {
            r = r.intersect(Rect::new(0, 0, fw, fh));
        }
        if r.is_empty() {
            continue;
        }
        // Keep the picture in register when the window cuts its top or left.
        o.cx += r.min_x - o.x;
        o.cy += r.min_y - o.y;
        (o.x, o.y, o.cw, o.ch) = (r.min_x, r.min_y, r.dx(), r.dy());
        list.push((o, r));
        bounds = bounds.union(r);
        forced = forced || o.forced;
    }
    if bounds.is_empty() || bounds.dx() > MAX_PICTURE_SIDE || bounds.dy() > MAX_PICTURE_SIDE {
        return None;
    }
    let mut img = Nrgba::new(Rect::new(0, 0, bounds.dx(), bounds.dy()));
    for (o, _) in &list {
        if let Some(pic) = pics.get(&o.object) {
            draw(&mut img, pic, p, o.x - bounds.min_x, o.y - bounds.min_y, o.cx, o.cy, o.cw, o.ch);
        }
    }
    Some(Subtitle { x: bounds.min_x, y: bounds.min_y, image: img, forced, ..Subtitle::default() })
}

impl crate::open::Disc {
    /// Reads the subtitle (PG) stream `pid` of a clip between two times (45 kHz ticks, in the
    /// clip's time base).
    pub fn subtitles(&self, clip: &str, pid: u16, from: u32, to: u32) -> Result<SubtitleWindow> {
        self.subtitles_in(clip, pid, -1, from, to)
    }

    /// `subtitles` within one time base of the clip (-1 = all). The read starts a little before
    /// `from`, since a picture is stored ahead of the time it shows.
    pub fn subtitles_in(&self, clip: &str, pid: u16, stc: i32, from: u32, to: u32) -> Result<SubtitleWindow> {
        self.subtitles_made(clip, pid, stc, from, to, |image| image)
    }

    /// `subtitles_in` with each picture handed to `make` as it is drawn (see [`subtitles_as`]).
    pub fn subtitles_made<P>(
        &self,
        clip: &str,
        pid: u16,
        stc: i32,
        from: u32,
        to: u32,
        make: impl FnMut(Nrgba) -> P,
    ) -> Result<SubtitleWindow<P>> {
        let Some(c) = self.clip(clip) else {
            return Err(crate::Error::other(format!("clip {clip}: no clip information")));
        };
        let (mut start, mut stop) = (0u32, 0u32);
        let lead = from.saturating_sub(45000 * 5);
        if let Some(e) = c.entry_at(c.video_pid(), stc, lead) {
            start = e.spn;
        }
        if let Some((f, t)) = c.stc_range(stc) {
            start = start.max(f);
            stop = t;
        }
        subtitles_as(|f| self.read_pid(clip, pid, start, stop, f), from, to, make)
    }
}
