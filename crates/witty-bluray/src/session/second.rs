// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A title's second sound and picture: a commentary mixed into the film's sound, and picture in
//! picture. The disc says which go together, where the picture lies and what is on (its programs
//! and buttons set player register 14); the viewer's own choice is kept in the same register, where
//! the disc's programs read it.

use witty_disc_session::{Action, Media, Presentation, SecondAudio, SecondVideo, TitleView, Track, new_media};

use super::Core;
use super::layout::{Laid, frame_size};
use crate::mpls::{PipPlace, PlayItem, Stream};
use crate::vm::PSR_SECONDARY;
use crate::{Error, Result};

/// Register 14: the second picture is shown.
const VIDEO_SHOWN: u32 = 1 << 31;
/// Register 14: the second sound is mixed in.
const AUDIO_SHOWN: u32 = 1 << 30;
/// The sub-path of a picture that runs on a clock of its own, from when it is turned on.
const ASYNCHRONOUS: i32 = 6;

/// What register 14 has on in a play item, as far as the disc's own lists allow it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct On {
    pub audio: Option<usize>,
    pub video: Option<usize>,
}

/// Whether the disc lets this second sound play: with a second picture, when that picture lists it; without one,
/// when it lists the main sound playing. One that lists none only goes with a picture.
pub(crate) fn sound_allowed(it: &PlayItem, audio: usize, main: i64, video: Option<usize>) -> bool {
    let Some(a) = it.sec_audio.get(audio) else { return false };
    match video.and_then(|v| it.sec_video.get(v)) {
        Some(v) => v.with_audio.iter().any(|n| usize::from(*n) == audio),
        None => a.with_audio.iter().any(|n| i64::from(*n) == main),
    }
}

/// What is on, from register 14, with the main sound `main` (from 0).
pub(crate) fn on(it: &PlayItem, register: u32, main: i64) -> On {
    let number = |v: u32| (v & 0xff) as usize; // from 1; 0xff is none
    let video =
        (register & VIDEO_SHOWN != 0).then(|| number(register >> 8)).and_then(|n| n.checked_sub(1)).filter(|v| *v < it.sec_video.len());
    let audio = (register & AUDIO_SHOWN != 0)
        .then(|| number(register))
        .and_then(|n| n.checked_sub(1))
        .filter(|a| sound_allowed(it, *a, main, video));
    On { audio, video }
}

/// Where a second picture lies, in shares of the first: its left edge, top edge and width. `size` is register 14's
/// own choice of size, which goes before the disc's table; 0 is none.
pub(crate) fn place(main: &Stream, second: &Stream, at: Option<PipPlace>, size: u32) -> (f64, f64, f64) {
    let at = at.unwrap_or_default();
    let ((mw, mh), (w, _)) = (frame_size(main.format), frame_size(second.format));
    let scale = match if (1..=5).contains(&size) { size as i32 } else { at.scale } {
        2 => 0.5,
        3 => 0.25,
        4 => 1.5,
        5 => return (0.0, 0.0, 1.0),
        _ => 1.0,
    };
    let width = (w as f64 * scale / mw as f64).min(1.0);
    // A place outside the picture is moved inside it.
    let x = (f64::from(at.x) / mw as f64).min(1.0 - width);
    let y = (f64::from(at.y) / mh as f64).min(1.0);
    (x, y, width)
}

/// A subtitle stream as a player is told of it: one it can't take out of the film's own stream is drawn from the
/// session's events.
pub(crate) fn subtitle_track(n: usize, s: &Stream) -> Track {
    let external = s.coding == 0x92 || s.entry_type != 1;
    let id = if external { 0 } else { i64::from(s.pid) };
    Track { n: n as i64, language: s.lang.clone(), id, external, ..Track::default() }
}

/// The subtitles register 2 has chosen for picture in picture (from 0), which are shown in place of the film's.
/// They count only while a picture that goes with them is shown.
pub(crate) fn pip_subtitle(it: &PlayItem, register: u32, video: Option<i64>) -> Option<i64> {
    let v = video.and_then(|v| it.sec_video.get(usize::try_from(v).ok()?))?;
    let n = (register >> 16 & 0xfff).checked_sub(1)?;
    (register >> 30 & 1 == 1 && v.with_pg.iter().any(|p| u32::from(*p) == n)).then_some(i64::from(n))
}

impl Core {
    /// Puts what is on into a title's media, and what the disc offers into its view. `item` is the play item,
    /// `start` where playback begins.
    pub(crate) fn add_seconds(&mut self, laid: &Laid, item: usize, start: f64, m: &mut Media, tv: &mut TitleView) {
        let Some(it) = laid.pl.items.get(item) else { return };
        let register = self.nav.registers().psr[PSR_SECONDARY];
        let mut is = on(it, register, tv.audio_n);
        if is.video != self.second_video {
            // A picture on its own clock begins where it was turned on, and goes on from there when
            // something else changes.
            self.second_video = is.video;
            self.second_since = start;
        }
        if let Some((n, s)) = is.video.and_then(|n| it.sec_video.get(n).map(|s| (n, s))) {
            match (self.second_media(laid, s, false), it.video.first()) {
                (Ok((media, at)), Some(main)) => {
                    // Its place when it is first seen: where playback starts, or where it begins if that is later.
                    let seen = start.max(at);
                    let ticks = |sec: f64| (sec.max(0.0) * 45000.0) as u32;
                    let film = laid.find(item).map_or(0, |p| p.start_pts.saturating_add(ticks(seen - p.start)));
                    let own = laid.pl.sub_paths.get(s.sub_path).and_then(|p| p.items.first()).map_or(0, |i| i.in_);
                    let own = own.saturating_add(ticks(seen - at));
                    let (x, y, width) = place(main, s, laid.pl.pip_place(item, n, film, own), (register >> 24) & 15);
                    let share = |v: f64| (v * 10000.0) as i64;
                    m.token += &format!("-v{}.{:x}.{}.{}.{}.{}", s.sub_path, s.pid, share(x), share(y), share(width), (at * 1000.0) as i64);
                    m.second_video = Some(SecondVideo { media, video: i64::from(s.pid), at, x, y, width });
                }
                // Its clip is missing: the film plays, and the picture isn't said to be on.
                _ => is.video = None,
            }
        }
        if let Some(s) = is.audio.and_then(|n| it.sec_audio.get(n)) {
            match self.second_media(laid, s, true) {
                Ok((media, at)) => {
                    m.token += &format!("-b{}.{:x}.{}", s.sub_path, s.pid, (at * 1000.0) as i64);
                    m.second_audio = Some(SecondAudio { media, audio: i64::from(s.pid), at });
                }
                Err(_) => is.audio = None,
            }
        }
        for (i, a) in it.sec_audio.iter().enumerate().filter(|(i, _)| sound_allowed(it, *i, tv.audio_n, is.video)) {
            tv.secondary_audio.push(Track {
                n: i as i64,
                language: a.lang.clone(),
                codec: a.coding_name(),
                channels: if a.format == 1 { 1 } else { 2 },
                id: i64::from(a.pid),
                ..Track::default()
            });
        }
        for (i, v) in it.sec_video.iter().enumerate() {
            tv.secondary_video.push(Track { n: i as i64, codec: v.coding_name(), id: i64::from(v.pid), ..Track::default() });
        }
        // The picture's own subtitles are offered while it is shown.
        if let Some(v) = is.video.and_then(|n| it.sec_video.get(n)) {
            for n in v.with_pg.iter().map(|n| usize::from(*n)).filter(|n| *n >= it.pg.len()) {
                if let Some(s) = it.subtitle(n) {
                    tv.subtitles.push(subtitle_track(n, s));
                }
            }
        }
        tv.secondary_audio_n = is.audio.map(|n| n as i64);
        tv.secondary_video_n = is.video.map(|n| n as i64);
    }

    /// Where a second stream is read from, and when it begins on the title's timeline: nothing and 0 for one in the
    /// title's own clips, else the clips of its sub-path, each placed where the disc puts it.
    fn second_media(&self, laid: &Laid, st: &Stream, sound: bool) -> Result<(Option<Box<Media>>, f64)> {
        if matches!(st.entry_type, 1 | 3) {
            return Ok((None, 0.0));
        }
        let sp = laid.pl.sub_paths.get(st.sub_path).ok_or_else(|| Error::other("the stream's sub-path is missing"))?;
        let own_clock = sp.type_ == ASYNCHRONOUS;
        let (mut parts, mut durations, mut starts, mut bases) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut next = self.second_since;
        for it in &sp.items {
            let clip = match st.sub_clip.checked_sub(1).and_then(|n| it.multi_clips.get(n)) {
                Some(c) => c.clip.as_str(),
                None => it.clip.as_str(),
            };
            let Some(c) = self.disc.clip(clip) else { continue };
            let (mut from, mut to) = c.stc_range(it.stc_id).unwrap_or((0, c.packets));
            // Reading starts at the entry point at or before the item's IN time.
            let mut first = c.stc.iter().find(|s| s.id == it.stc_id).map_or(it.in_, |s| s.start.min(it.in_));
            if let Some(e) = c.entry_at(st.pid, it.stc_id, it.in_).filter(|e| e.pts <= it.in_) {
                (from, first) = (e.spn, e.pts);
            }
            if let Some(e) = c.entry_at(st.pid, it.stc_id, it.out)
                && e.spn > from
                && it.out < c.end_pts(it.stc_id)
            {
                to = e.spn;
            }
            let lead = f64::from(it.in_ - first) / 45000.0;
            let start = if own_clock {
                next
            } else {
                // Its play item isn't in what is shown: neither is this stretch.
                let Some(pi) = laid.find(it.sync_item) else { continue };
                pi.start + (i64::from(it.sync_start) - i64::from(pi.start_pts)) as f64 / 45000.0 - lead
            };
            let length = f64::from(it.out.saturating_sub(first)) / 45000.0;
            if length <= 0.0 {
                continue;
            }
            parts.push(self.clip_extents(clip, from, to)?);
            durations.push(length);
            starts.push(start);
            bases.push(i64::from(first) * 2);
            next = start + length;
        }
        let Some(&begins) = starts.first() else { return Err(Error::other("the stream's sub-path has no clips here")) };
        let mut m = new_media("mpegts", "", &parts, &durations);
        m.token = format!("s{}-{:x}", st.sub_path, st.pid);
        for ((s, start), base) in m.segments.iter_mut().zip(&starts).zip(bases) {
            // Stretches may lie apart: a commentary is silent for a while.
            s.start_sec = start - begins;
            s.base_pts = base;
        }
        m.duration = next - begins;
        m.r#loop = own_clock && sp.repeat;
        if sound {
            m.audio = i64::from(st.pid);
        } else {
            m.video = i64::from(st.pid);
            m.deinterlace = matches!(st.format, 1 | 2 | 4);
        }
        if begins < 0.0 {
            // It is read from before the title's start: that much of it is skipped.
            m.start_sec = -begins;
            return Ok((Some(Box::new(m)), 0.0));
        }
        Ok((Some(Box::new(m)), begins))
    }

    /// The viewer turns the second sound or picture on or off, or chooses another.
    pub(crate) fn choose_second(&mut self, a: &Action) -> Presentation {
        let video = a.kind == "secondaryVideo";
        let what = if video { "the second picture" } else { "the second sound" };
        let cur = self.cur();
        let (Some(st), Some(laid), Some(tv)) = (self.step.clone(), self.playlist.clone(), cur.title.as_ref()) else { return cur };
        let Some(it) = laid.pl.items.get(st.item) else { return cur };
        let (offered, playing) =
            if video { (&tv.secondary_video, tv.secondary_video_n) } else { (&tv.secondary_audio, tv.secondary_audio_n) };
        if a.on && !offered.iter().any(|t| t.n == a.stream) {
            return cur;
        }
        if a.on != playing.is_some()
            && let Some(p) = self.refused(&a.kind, &format!("turning {what} {}", if a.on { "on" } else { "off" }))
        {
            return p;
        }
        let register = self.nav.registers().psr[PSR_SECONDARY];
        let had = if video { register >> 8 } else { register } & 0xff;
        // Until something is chosen, the first counts as chosen.
        let had = if had == 0xff { 0 } else { i64::from(had) - 1 };
        if a.on
            && had != a.stream
            && let Some(p) = self.refused(&format!("{}Change", a.kind), &format!("changing {what}"))
        {
            return p;
        }
        let (main, sound) = (tv.audio_n, i64::from(register & 0xff) - 1);
        if !video {
            self.nav.set_secondary_audio(a.on.then_some(a.stream as u32 + 1));
        } else if a.on {
            self.nav.set_secondary_video(Some(a.stream as u32 + 1));
            // The picture's own sound comes with it, unless one that goes with it is on.
            let with = &it.sec_video[a.stream as usize].with_audio;
            if register & AUDIO_SHOWN == 0 || !with.iter().any(|n| i64::from(*n) == sound) {
                self.nav.set_secondary_audio(with.first().map(|n| u32::from(*n) + 1));
            }
        } else {
            self.nav.set_secondary_video(None);
            // And goes with it, unless it may play without.
            if !usize::try_from(sound).is_ok_and(|n| sound_allowed(it, n, main, None)) {
                self.nav.set_secondary_audio(None);
            }
        }
        self.seek_to = a.position_sec;
        self.present(st, true)
    }
}
