// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Titles: a playlist presented with its chapters, tracks and locks.

use witty_disc_session::{Presentation, TitleView, Track};

use super::Core;
use super::lang3;
use super::layout::frame_size;
use crate::nav::Step;
use crate::vm::{PSR_ANGLE, PSR_PG};
use crate::{Error, Result};

impl Core {
    pub(crate) fn build_title(&mut self, st: &Step, p: &mut Presentation) -> Result<()> {
        let pl = st.playlist.clone().ok_or_else(|| Error::other("the playlist is empty"))?;
        if st.item >= pl.items.len() {
            return Err(Error::other("the playlist is empty"));
        }
        let laid = self.layout(&pl, Self::one_item(st));
        self.playlist = Some(laid.clone());
        let it = &pl.items[st.item];
        let (audio_n, audio) = self.audio_for(it);
        let mut m = self.build_media(&laid, it, audio)?;
        p.music = self.music_for(&pl, audio);
        m.still_sec = st.still_sec;
        let mut start = 0.0;
        if let Some(pi) = laid.find(st.item) {
            start = pi.start;
            if st.time > pi.start_pts {
                start += f64::from(st.time - pi.start_pts) / 45000.0;
            }
        }
        if let Some(s) = self.start_at {
            start = s;
        }
        if self.seek_to > 0.0 {
            start = self.seek_to;
        }
        self.seek_to = 0.0;
        if start > 0.0
            && let Ok(loc) = self.locate_laid(&laid, start)
        {
            m.start_sec = start;
            m.start_offset = loc.offset;
            m.start_at = loc.sec;
            m.start_pts = loc.pts;
        }
        // The viewer's subtitle language turns subtitles on once, for the first title; after that the
        // disc's menus and the viewer's choices rule.
        let want = lang3(&self.prefs.subtitle_language);
        if !want.is_empty()
            && !self.subs_applied
            && let Some(i) = it.pg.iter().position(|s| s.lang == want)
        {
            self.nav.set_subtitle(i as u32 + 1, true);
        }
        self.subs_applied = true;
        let regs = self.nav.registers();
        let mut sub_n = -1i64;
        let pg = regs.psr[PSR_PG];
        let g = (pg & 0xfff) as usize;
        if pg >> 31 == 1 && g >= 1 && g <= it.pg.len() {
            sub_n = g as i64 - 1;
        }
        // Forced text comes from the subtitle stream in the language being heard; failing that, the
        // stream the disc has selected.
        let mut forced = sub_n;
        if forced < 0 {
            if g >= 1 && g <= it.pg.len() {
                forced = g as i64 - 1;
            }
            if let Some(a) = audio
                && let Some(i) = it.pg.iter().position(|s| s.lang == a.lang)
            {
                forced = i as i64;
            }
        }
        let mut chapter = 1;
        for (i, c) in laid.chapters.iter().enumerate() {
            if *c <= start + 0.5 {
                chapter = i as i64 + 1;
            }
        }
        let (fw, fh) = it.video.first().map_or((1920, 1080), |v| frame_size(v.format));
        let angle = i64::from(regs.psr[PSR_ANGLE]);
        p.kind = "title".to_string();
        let aspect = m.aspect.clone();
        let mut tv = TitleView {
            ttn: i64::from(pl.number),
            chapter,
            duration: laid.duration,
            start_sec: start,
            chapters: laid.chapters.clone(),
            audio_n,
            sub_n,
            frame_w: fw,
            frame_h: fh,
            aspect,
            forced_stream: forced,
            angle,
            angles: it.angles.len() as i64,
            locks: self.locks(&pl),
            ..TitleView::default()
        };
        for (i, a) in it.audio.iter().enumerate() {
            let ch = match a.format {
                1 => 1,
                6 | 12 => 6,
                _ => 2,
            };
            tv.audio.push(Track {
                n: i as i64,
                language: a.lang.clone(),
                codec: a.coding_name(),
                channels: ch,
                id: i64::from(a.pid),
                ..Track::default()
            });
        }
        for (i, sub) in it.pg.iter().enumerate() {
            let mut t = Track { n: i as i64, language: sub.lang.clone(), id: i64::from(sub.pid), ..Track::default() };
            if sub.coding == 0x92 || sub.entry_type != 1 {
                t.id = 0;
                t.external = true;
            }
            tv.subtitles.push(t);
        }
        self.add_seconds(&laid, st.item, start, &mut m, &mut tv);
        p.media = Some(m);
        p.title = Some(tv);
        Ok(())
    }

    /// Records where the viewer is in the title, for Resume.
    pub(crate) fn sync_position(&mut self, pos: f64) {
        let Some(pl) = &self.playlist else { return };
        if self.current.as_ref().is_none_or(|c| c.kind != "title") || pos <= 0.0 {
            return;
        }
        if let Some(pi) = pl.items.iter().rev().find(|pi| pi.start <= pos + 0.01) {
            self.nav.set_time(pi.item as u32, pi.start_pts.saturating_add(((pos - pi.start) * 45000.0) as u32));
        }
        for (i, c) in pl.chapters.iter().enumerate() {
            if *c <= pos + 0.5 {
                self.nav.set_chapter(i as u32 + 1);
            }
        }
    }
}
