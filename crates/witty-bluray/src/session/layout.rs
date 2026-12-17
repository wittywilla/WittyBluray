// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A playlist laid out on one timeline, and the stream a player decodes for it: the clips' byte
//! ranges, one segment per play item.

use std::sync::Arc;

use witty_disc_session::{Extent, Location, Media, new_media};

use super::BluraySession;
use crate::mpls::{PlayItem, Playlist, Stream, SubPath};
use crate::vm::{PSR_ANGLE, PSR_AUDIO};
use crate::{Error, Result};

/// A playlist laid out on one timeline.
#[derive(Debug, Clone)]
pub(crate) struct Laid {
    pub pl: Arc<Playlist>,
    /// The one item this presents, or `None` for all.
    pub only: Option<usize>,
    pub items: Vec<PlayedItem>,
    pub duration: f64,
    pub chapters: Vec<f64>,
}

/// One play item's place on the timeline and in its clip.
#[derive(Debug, Clone)]
pub(crate) struct PlayedItem {
    /// Its index in the playlist.
    pub item: usize,
    pub clip: String,
    pub stc: i32,
    /// Seconds into the playlist.
    pub start: f64,
    pub duration: f64,
    /// The entry point the stream begins at (45 kHz).
    pub start_pts: u32,
    pub spn: [u32; 2],
    /// Byte offset in the stream.
    pub base: i64,
}

impl Laid {
    pub(crate) fn find(&self, item: usize) -> Option<&PlayedItem> {
        self.items.iter().find(|p| p.item == item)
    }
}

/// 480i, 576i and 1080i discs.
/// Whether a picture is high dynamic range: HEVC with an HDR transfer, or the wide BT.2020 colours.
pub(crate) fn is_hdr(v: &Stream) -> bool {
    v.coding == 0x24 && (v.dynamic_range >= 1 || v.color_space == 2)
}

pub(crate) fn is_interlaced(it: &PlayItem) -> bool {
    matches!(it.video.first().map(|v| v.format), Some(1 | 2 | 4))
}

/// A picture's size in pixels, by the playlist's video format code.
pub(crate) fn frame_size(format: i32) -> (i64, i64) {
    match format {
        1 | 3 => (720, 480),
        2 | 7 => (720, 576),
        5 => (1280, 720),
        8 => (3840, 2160),
        _ => (1920, 1080),
    }
}

impl BluraySession {
    /// Puts a playlist's items on one timeline, each starting at the entry point at or before its IN
    /// time. `only` picks one item.
    pub(crate) fn layout(&self, pl: &Arc<Playlist>, only: Option<usize>) -> Laid {
        let mut out = Laid { pl: pl.clone(), only, items: Vec::new(), duration: 0.0, chapters: Vec::new() };
        let angle = self.nav.registers().psr[PSR_ANGLE] as usize;
        let mut t = 0.0f64;
        let mut base = 0i64;
        for (i, it) in pl.items.iter().enumerate() {
            if only.is_some_and(|o| o != i) {
                continue;
            }
            let mut clip_name = it.clip.as_str();
            if angle >= 2 && angle <= it.angles.len() {
                clip_name = &it.angles[angle - 1].clip;
            }
            let Some(c) = self.disc.clip(clip_name) else { continue };
            let mut pi = PlayedItem {
                item: i,
                clip: clip_name.to_string(),
                stc: it.stc_id,
                start: t,
                duration: 0.0,
                start_pts: it.in_,
                spn: [0, c.packets],
                base,
            };
            if let Some((f, to)) = c.stc_range(it.stc_id) {
                pi.spn = [f, to];
            }
            if let Some(e) = c.entry_at(c.video_pid(), it.stc_id, it.in_) {
                pi.start_pts = e.pts;
                pi.spn[0] = e.spn;
            }
            if let Some(e) = c.entry_at(c.video_pid(), it.stc_id, it.out)
                && e.spn > pi.spn[0]
                && it.out < c.end_pts(it.stc_id)
            {
                pi.spn[1] = e.spn;
            }
            if it.out > pi.start_pts {
                pi.duration = f64::from(it.out - pi.start_pts) / 45000.0;
            }
            if it.still_mode != 0 && pi.duration < 1.0 {
                pi.duration = 1.0; // a still is often one frame; a stream needs some length
            }
            t += pi.duration;
            base += i64::from(pi.spn[1].saturating_sub(pi.spn[0])) * 192;
            out.items.push(pi);
        }
        out.duration = t;
        // The engine's chapters: marks that name no play item are left out, a mark outside its item
        // is moved inside it, and they come in playing order. They are placed on this timeline, which
        // starts each item at an entry point.
        for c in pl.chapters().unwrap_or_default() {
            let Some(pi) = out.find(c.item) else { continue };
            let mut at = pi.start + (i64::from(c.clip_time) - i64::from(pi.start_pts)) as f64 / 45000.0;
            if at < pi.start {
                at = pi.start;
            }
            if out.chapters.last().is_none_or(|l| at > *l + 0.001) {
                out.chapters.push(at);
            }
        }
        out
    }

    /// A stretch of a clip's stream file as byte ranges, found with `DiscFs::place`: the file the
    /// offsets count in, and a part the disc doesn't record as a zero extent (offset -1).
    pub(crate) fn clip_extents(&self, clip: &str, from_spn: u32, to_spn: u32) -> Result<Vec<Extent>> {
        let place = self.disc.clip_place(clip)?;
        let (from, to) = (i64::from(from_spn) * 192, i64::from(to_spn) * 192);
        let mut cut = Vec::new();
        let mut off = 0i64;
        for e in &place.extents {
            let (a, b) = (off, off.saturating_add(e.length));
            off = b;
            let (lo, hi) = (a.max(from), b.min(to));
            if hi <= lo {
                continue;
            }
            let offset = if e.zero || e.offset < 0 { -1 } else { e.offset + (lo - a) };
            cut.push(Extent { file: place.source.clone(), offset, length: hi - lo });
        }
        if cut.is_empty() {
            return Err(Error::other(format!("clip {clip} is missing from the disc")));
        }
        Ok(cut)
    }

    /// Lays out the stream of a playlist.
    pub(crate) fn build_media(&self, laid: &Laid, it: &PlayItem, audio: Option<&Stream>) -> Result<Media> {
        if it.video.is_empty() && audio.is_none() {
            return Err(Error::other("this playlist has neither picture nor sound"));
        }
        let mut parts = Vec::new();
        let mut durations = Vec::new();
        let mut bases = Vec::new();
        for pi in &laid.items {
            parts.push(self.clip_extents(&pi.clip, pi.spn[0], pi.spn[1])?);
            durations.push(pi.duration);
            bases.push(i64::from(pi.start_pts) * 2);
        }
        if parts.is_empty() {
            return Err(Error::other("this playlist has no clips"));
        }
        let mut m = new_media("mpegts", "", &parts, &durations);
        for (s, b) in m.segments.iter_mut().zip(bases) {
            s.base_pts = b;
        }
        let angle = self.nav.registers().psr[PSR_ANGLE];
        m.token = format!("p{:05}-g{angle}", laid.pl.number);
        if let Some(o) = laid.only {
            m.token += &format!("-i{o}");
        }
        if let Some(v) = it.video.first() {
            m.video = i64::from(v.pid);
        }
        // A sound kept outside the main stream (a browsable slideshow's music) isn't in this media: it
        // is the presentation's `music`, from `music_for`.
        if let Some(a) = audio.filter(|a| a.entry_type == 1) {
            m.audio = i64::from(a.pid);
            m.token += &format!("-a{:x}", m.audio);
        }
        m.duration = laid.duration;
        m.deinterlace = is_interlaced(it);
        m.aspect = self.aspect_of(it).to_string();
        if let Some(v) = it.video.first() {
            m.hdr = is_hdr(v);
            m.picture_height = frame_size(v.format).1;
        }
        Ok(m)
    }

    /// The music under a still picture or a browsable slideshow: the chosen audio stream when the disc
    /// keeps it in a sub-path, as a second stream on its own clock. It plays again when it ends if
    /// the sub-path says so.
    pub(crate) fn music_for(&self, pl: &Playlist, audio: Option<&Stream>) -> Option<Media> {
        let a = audio.filter(|a| a.entry_type != 1)?;
        let (mut m, repeat) = self.sub_path_media(pl, a).ok()?;
        m.r#loop = repeat;
        Some(m)
    }

    /// The clips of a sub-path as a stream of their own, for a stream kept outside the main path
    /// (browsable slideshow music, for one), and whether it plays again when it ends. A presentation
    /// carries it as `music`, beside its `media`.
    pub fn sub_path_media(&self, pl: &Playlist, st: &Stream) -> Result<(Media, bool)> {
        let sp: &SubPath = pl.sub_paths.get(st.sub_path).ok_or_else(|| Error::other("the stream's sub-path is missing"))?;
        let mut parts = Vec::new();
        let mut durations = Vec::new();
        for it in &sp.items {
            let Some(c) = self.disc.clip(&it.clip) else { continue };
            let (mut from, to) = (0u32, c.packets);
            if let Some(e) = c.entry_at(c.video_pid(), it.stc_id, it.in_) {
                from = e.spn;
            }
            parts.push(self.clip_extents(&it.clip, from, to)?);
            durations.push(if it.out > it.in_ { f64::from(it.out - it.in_) / 45000.0 } else { 0.0 });
        }
        if parts.is_empty() {
            return Err(Error::other("the stream's sub-path has no clips"));
        }
        let mut m = new_media("mpegts", "", &parts, &durations);
        m.token = format!("s{}-{:x}", st.sub_path, st.pid);
        m.audio = i64::from(st.pid);
        m.duration = durations.iter().sum();
        Ok((m, sp.repeat))
    }

    /// The picture's shape: standard-definition material on a Blu-ray can be either.
    pub(crate) fn aspect_of(&self, it: &PlayItem) -> &'static str {
        if let Some(v) = it.video.first()
            && let Some(c) = self.disc.clip(&it.clip)
            && let Some(cs) = c.stream(v.pid)
            && cs.aspect == 2
        {
            return "4:3";
        }
        "16:9"
    }

    /// Picks the audio stream for the first item: the register's choice when it is in the clip, else
    /// the first. Returns the index and the stream (-1 and `None` for no audio).
    pub(crate) fn audio_for<'a>(&mut self, it: &'a PlayItem) -> (i64, Option<&'a Stream>) {
        let n = self.nav.registers().psr[PSR_AUDIO] as usize;
        if n >= 1 && n <= it.audio.len() {
            return ((n - 1) as i64, Some(&it.audio[n - 1]));
        }
        if let Some(a) = it.audio.first() {
            self.nav.set_audio(1);
            return (0, Some(a));
        }
        (-1, None)
    }

    /// Finds the entry point to start decoding from for a playlist position. The clip's own map has
    /// it, so the disc isn't touched.
    pub(crate) fn locate_laid(&self, laid: &Laid, sec: f64) -> Result<Location> {
        let Some(first) = laid.items.first() else {
            return Err(Error::other("the playlist has no clips"));
        };
        let mut pi = first;
        for x in &laid.items {
            if x.start <= sec + 0.01 {
                pi = x;
            }
        }
        let mut loc = Location { offset: pi.base, sec: pi.start, pts: i64::from(pi.start_pts) * 2 };
        let Some(c) = self.disc.clip(&pi.clip) else { return Ok(loc) };
        let want = pi.start_pts.saturating_add(((sec - pi.start).max(0.0) * 45000.0) as u32);
        if let Some(e) = c.entry_at(c.video_pid(), pi.stc, want)
            && e.spn >= pi.spn[0]
            && e.spn < pi.spn[1]
            && e.pts >= pi.start_pts
        {
            loc.offset = pi.base + i64::from(e.spn - pi.spn[0]) * 192;
            loc.sec = pi.start + f64::from(e.pts - pi.start_pts) / 45000.0;
            loc.pts = i64::from(e.pts) * 2;
        }
        Ok(loc)
    }
}
