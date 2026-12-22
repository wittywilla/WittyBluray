// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Menus: the page on show, the buttons and how they are pressed and moved between, the pictures
//! (overlay, highlight frames, page transitions) drawn into PNGs, and the keys.

use std::collections::HashMap;
use std::sync::Arc;

use witty_disc_session::{ButtonView, Media, Menu as MenuView, Presentation};

use witty_disc_session::log::{MENUS, note, quietly};

use super::Core;
use super::layout::Laid;
use super::png::encode;
use super::second::pip_subtitle;
use crate::graphics::{Nrgba, Rect};
use crate::ig::{Button, ButtonState, Menu, NO_BUTTON, Page};
use crate::mpls::{PlayItem, Playlist, Stream};
use crate::nav::{Step, StepKind};
use crate::sound::NO_SOUND;
use crate::vm::{Effects, PSR_ANGLE, PSR_AUDIO, PSR_BUTTON, PSR_PG, PSR_SECONDARY};
use crate::{Error, Result};

/// The largest menu that is drawn: a Ultra HD frame.
pub(crate) const MAX_DRAW_WIDTH: i64 = 3840;
/// The largest menu that is drawn: a Ultra HD frame.
pub(crate) const MAX_DRAW_HEIGHT: i64 = 2160;

/// Whether a menu is a size that can be drawn. A menu's frame is allocated whole for each picture
/// drawn, so a menu beyond what a disc has is refused before anything is drawn.
pub(crate) fn drawable(m: &Menu) -> bool {
    (1..=MAX_DRAW_WIDTH).contains(&m.width) && (1..=MAX_DRAW_HEIGHT).contains(&m.height)
}

/// The menu page on show and what the viewer and the disc have done to it.
pub(crate) struct MenuState {
    pub menu: Arc<Menu>,
    pub page: usize,
    pub selected: i64,
    pub enabled: HashMap<i64, bool>,
    pub disabled: HashMap<i64, bool>,
    /// The disc changed page with its transition off.
    pub skip_effect: bool,
}

impl MenuState {
    pub(crate) fn page(&self) -> Option<&Page> {
        self.menu.pages.get(self.page)
    }
}

/// What a menu view's pictures are drawn from.
pub(crate) struct Art {
    menu: Arc<Menu>,
    page: usize,
    buttons: Vec<i64>,
    /// The size the pictures below were drawn at: `None` is the menu's own.
    size: Option<(u32, u32)>,
    overlay: Option<Vec<u8>>,
    highlights: HashMap<i64, Vec<u8>>,
}

/// The size to draw a menu at for a viewer who asked for `want`: no larger than the largest menu drawn (keeping the
/// shape asked for), and `None` (the menu's own size) when nothing usable was asked or it is the menu's own.
fn draw_size(want: Option<(u32, u32)>, menu: &Menu) -> Option<(u32, u32)> {
    let (w, h) = want.filter(|&(w, h)| w > 0 && h > 0)?;
    let shrink = (MAX_DRAW_WIDTH as f64 / f64::from(w)).min(MAX_DRAW_HEIGHT as f64 / f64::from(h)).min(1.0);
    let (w, h) = (((f64::from(w) * shrink).round() as u32).max(1), ((f64::from(h) * shrink).round() as u32).max(1));
    (i64::from(w) != menu.width || i64::from(h) != menu.height).then_some((w, h))
}

/// A picture drawn at the menu's own size, resampled to `size`: a tent filter on premultiplied alpha, so edges come
/// out smooth in their own colour (no dark halo) and with no ringing at hard edges.
fn at_size(img: Nrgba, size: Option<(u32, u32)>) -> Option<Nrgba> {
    use fast_image_resize::images::{Image, ImageRef};
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
    let Some((w, h)) = size else { return Some(img) };
    let from = ImageRef::new(u32::try_from(img.rect.dx()).ok()?, u32::try_from(img.rect.dy()).ok()?, &img.pix, PixelType::U8x4).ok()?;
    let mut to = Image::new(w, h, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(true);
    Resizer::new().resize(&from, &mut to, &opts).ok()?;
    let mut out = Nrgba::new(Rect::new(0, 0, i64::from(w), i64::from(h)));
    out.pix = to.into_vec();
    for p in out.pix.chunks_exact_mut(4) {
        if p[3] == 0 {
            p.fill(0);
        }
    }
    Some(out)
}

/// How fast a page's button animations run: the video frame rate divided by the page's animation
/// rate code (0 = no animation).
fn animation_fps(page: &Page, rate: i32, index_rate: i32) -> f64 {
    if page.animation_rate <= 0 {
        return 0.0;
    }
    let rates = |c: i32| match c {
        1 => 23.976,
        2 => 24.0,
        3 => 25.0,
        4 => 29.97,
        6 => 50.0,
        7 => 59.94,
        _ => 0.0,
    };
    let mut fps = rates(rate);
    if fps == 0.0 {
        fps = rates(index_rate);
    }
    if fps == 0.0 {
        fps = 24.0;
    }
    fps / page.animation_rate as f64
}

fn reference(id: i64) -> i64 {
    if id == NO_BUTTON { 0 } else { id + 1 }
}

impl Core {
    fn menu_page(&self) -> Option<(&MenuState, &Page)> {
        let ms = self.menu.as_ref()?;
        Some((ms, ms.page()?))
    }

    /// Runs a menu button's commands.
    pub(crate) fn press(&mut self, n: i64) -> Presentation {
        let cur = self.cur();
        if cur.menu.is_none() {
            return cur;
        }
        let Some((_, page)) = self.menu_page() else { return cur };
        let Some(b) = page.button(n - 1) else { return cur };
        let (id, cmds) = (b.id, b.commands.clone());
        note(MENUS, || format!("button {n} pressed, with {} commands", cmds.len()));
        if let Some(ms) = self.menu.as_mut() {
            ms.selected = id;
        }
        self.touch_menu_state();
        let before = self.chosen_streams();
        let st = self.nav.press_button(&cmds);
        self.sync_timer();
        if st.kind != StepKind::Stay {
            return self.show(st);
        }
        let fx = st.effects.unwrap_or_default();
        let now = self.chosen_streams();
        let mut out = if cur.kind == "title" && before.1 != now.1 {
            self.streams_chosen(&fx)
        } else if before.0 != now.0 {
            // Subtitles need no other stream: the film just goes on.
            let cur = self.subtitles_chosen(cur);
            self.press_effects(&fx, cur)
        } else {
            self.press_effects(&fx, cur)
        };
        // The player is told once, in this answer, whichever way it ends. What the session keeps never
        // says it, or the next answer would say it again.
        if let Some(still) = fx.still {
            out.pause = Some(still);
        }
        out
    }

    /// The registers of the streams playing: the subtitles', then sound, angle and the second streams.
    fn chosen_streams(&self) -> (u32, [u32; 3]) {
        let r = &self.nav.registers().psr;
        (r[PSR_PG], [r[PSR_AUDIO], r[PSR_ANGLE], r[PSR_SECONDARY]])
    }

    /// A title that shows the subtitles the registers say now.
    fn subtitles_chosen(&mut self, mut p: Presentation) -> Presentation {
        let pg = self.nav.registers().psr[PSR_PG];
        let item = self.step.as_ref().map_or(0, |s| s.item);
        let it = self.playlist.as_ref().and_then(|l| l.pl.items.get(item));
        if let Some(tv) = p.title.as_mut() {
            let pip = it.and_then(|it| pip_subtitle(it, pg, tv.secondary_video_n));
            let n = pip.unwrap_or(i64::from(pg & 0xfff) - 1);
            if tv.subtitles.iter().any(|t| t.n == n) {
                tv.sub_n = if pip.is_some() || pg >> 31 == 1 { n } else { -1 };
                tv.forced_stream = n;
                self.current = Some(p.clone());
            }
        }
        p
    }

    /// A pop-up menu's button chose another sound, angle or second stream: the film goes on from where it is, with it.
    fn streams_chosen(&mut self, fx: &Effects) -> Presentation {
        self.apply_effects(fx);
        self.seek_to = self.here;
        let st = self.step.clone().unwrap_or_default();
        let mut p = self.present(st, true);
        if fx.popup_off
            && let Some(m) = p.menu.as_mut()
        {
            m.closed = true;
        }
        p
    }

    fn press_effects(&mut self, fx: &Effects, cur: Presentation) -> Presentation {
        if self.apply_effects(fx) {
            if cur.kind == "title" && cur.menu.as_ref().is_some_and(|m| m.popup) {
                // The pop-up menu changed page or buttons: same film, new layer.
                let mut p = cur;
                if let Some(menu) = self.menu.as_ref().map(|m| m.menu.clone()) {
                    let rate = self.video_rate(self.step.as_ref());
                    self.menu_view(&mut p, &menu, true, rate);
                }
                self.current = Some(p.clone());
                return p;
            }
            let st = self.step.clone().unwrap_or_default();
            return self.present(st, true); // the page or its buttons changed
        }
        let sel = self.menu.as_ref().map_or(0, |m| m.selected);
        let mut p = self.move_selection(sel);
        if fx.popup_off
            && let Some(m) = p.menu.as_mut()
        {
            // Tell the player to hide the pop-up, without remembering it as closed.
            m.closed = true;
        }
        p
    }

    /// Applies a button's effects to the menu state and says whether the screen must be rebuilt.
    fn apply_effects(&mut self, fx: &Effects) -> bool {
        let Some(ms) = self.menu.as_mut() else { return false };
        let mut rebuild = false;
        let menu = ms.menu.clone();
        if let Some(bp) = &fx.button_page {
            if bp.set_page
                && let Some(i) = menu.pages.iter().position(|p| p.id == i64::from(bp.page))
                && i != ms.page
            {
                ms.page = i;
                ms.enabled.clear();
                ms.disabled.clear();
                ms.selected = menu.pages[i].default_selected;
                ms.skip_effect = bp.page_effect_off;
                rebuild = true;
            }
            if bp.set_button {
                ms.selected = i64::from(bp.button);
            }
        }
        let Some(page) = menu.pages.get(ms.page) else { return rebuild };
        for id in &fx.enable_button {
            let id = i64::from(*id);
            // A group shows one button at a time: enabling one replaces the others.
            for g in &page.bogs {
                if g.buttons.iter().any(|b| b.id == id) {
                    for b in &g.buttons {
                        ms.enabled.remove(&b.id);
                    }
                }
            }
            ms.enabled.insert(id, true);
            ms.disabled.remove(&id);
            rebuild = true;
        }
        for id in &fx.disable_button {
            let id = i64::from(*id);
            ms.disabled.insert(id, true);
            ms.enabled.remove(&id);
            rebuild = true;
        }
        rebuild
    }

    pub(crate) fn select_button(&mut self, n: i64) -> Presentation {
        if self.menu.is_none() {
            return self.cur();
        }
        self.move_selection(n - 1)
    }

    /// Updates the selected button without changing the screen.
    fn move_selection(&mut self, id: i64) -> Presentation {
        let cur = self.cur();
        let (Some(ms), Some(_)) = (self.menu.as_mut(), cur.menu.as_ref()) else { return cur };
        ms.selected = id;
        let mut p = cur;
        if let Some(m) = p.menu.as_mut() {
            m.selected = id + 1;
        }
        self.current = Some(p.clone());
        p
    }

    pub(crate) fn key_press(&mut self, key: &str) -> Presentation {
        let cur = self.cur();
        match key {
            "menu" | "root" | "title" => {
                let st = self.nav.menu_call();
                return self.show(st);
            }
            "resume" => {
                let st = self.nav.resume();
                return self.show(st);
            }
            "return" => return cur,
            "next" | "prev" => {
                // A slideshow's pictures, one at a time.
                let d = if key == "prev" { -1 } else { 1 };
                return match self.nav.skip_item(d) {
                    Some(st) => self.show(st),
                    None => cur,
                };
            }
            _ => {}
        }
        if cur.menu.as_ref().is_none_or(|m| m.buttons.is_empty()) {
            return cur;
        }
        let Some((ms, page)) = self.menu_page() else { return cur };
        let visible: Vec<i64> = page.visible(&ms.enabled, &ms.disabled).iter().map(|b| b.id).collect();
        let sel = match page.button(ms.selected) {
            Some(b) => b,
            None => match visible.first().and_then(|id| page.button(*id)) {
                Some(b) => b,
                None => return cur,
            },
        };
        let next = match key {
            "up" => sel.up,
            "down" => sel.down,
            "left" => sel.left,
            "right" => sel.right,
            "enter" | "ok" | "select" => {
                let id = sel.id;
                return self.press(id + 1);
            }
            _ => return cur,
        };
        if next == NO_BUTTON || page.button(next).is_none() {
            return cur;
        }
        // A hidden or disabled neighbour cannot take the selection.
        if !visible.contains(&next) {
            return cur;
        }
        if page.button(next).is_some_and(|b| b.auto_action) {
            return self.press(next + 1);
        }
        self.move_selection(next)
    }

    pub(crate) fn build_menu(&mut self, st: &Step, p: &mut Presentation) -> Result<()> {
        let pl = st.playlist.clone().ok_or_else(|| Error::other("There is nothing to play here."))?;
        if st.item >= pl.items.len() {
            return Err(Error::other("the menu's playlist is empty"));
        }
        let it = &pl.items[st.item];
        let mut menu = None;
        if st.menu {
            menu = self.load_menu(st);
            if menu.is_none() {
                return Err(Error::other("the menu graphics could not be read"));
            }
        } else {
            self.menu = None;
        }
        let (laid, audio, m) = self.menu_media(st, &pl, it)?;
        p.music = self.music_for(&pl, audio);
        p.kind = "menu".to_string();
        p.media = Some(m);
        let Some(menu) = menu else {
            p.menu = Some(MenuView {
                width: 1920,
                height: 1080,
                aspect: self.aspect_of(it).to_string(),
                buttons: Vec::new(),
                ..MenuView::default()
            });
            return Ok(());
        };
        let rate = self.video_rate(Some(st));
        self.menu_view(p, &menu, false, rate);
        if let Some(v) = p.menu.as_mut() {
            // Selection ends by itself at its time, pressing the default button; the menu's buttons go
            // when the composition ends. The times are the stream's: this stream starts at the item's
            // first entry point.
            let mut base = f64::from(it.in_) / 45000.0;
            if let Some(pi) = laid.find(st.item) {
                base = f64::from(pi.start_pts) / 45000.0;
            }
            if let Some(page) = self.menu.as_ref().and_then(|m| m.page()) {
                let t = menu.selection_timeout - base;
                if menu.selection_timeout > 0.0 && t > 0.0 && t < laid.duration && page.button(page.default_activated).is_some() {
                    v.forced_action = page.default_activated + 1;
                    v.action_at_sec = t;
                }
            }
            let t = menu.timeout - base;
            if menu.timeout > 0.0 && t > 0.0 && t < laid.duration - 0.5 {
                v.buttons_until_sec = t;
            }
        }
        Ok(())
    }

    /// The stream of a step that shows as a menu, with how it is laid out and its sound.
    fn menu_media<'a>(&mut self, st: &Step, pl: &Arc<Playlist>, it: &'a PlayItem) -> Result<(Laid, Option<&'a Stream>, Media)> {
        let laid = self.layout(pl, Self::one_item(st));
        let (_, audio) = self.audio_for(it);
        let mut m = self.build_media(&laid, it, audio)?;
        // A menu loops only if the disc's program plays it again when it ends; a menu that moves on by
        // itself (to the film, after a while) must get to.
        m.r#loop = st.still_sec == 0.0 && self.nav.loops_at_end(Some(st));
        m.still_sec = st.still_sec;
        Ok((laid, audio, m))
    }

    /// The menu clip that plays when the one showing has ended, found by a copy of the navigator so that
    /// nothing changes (Go: `prefetchNext`). A clip that loops or waits for the viewer has none, and what a
    /// Java program does next isn't known. The next menu's graphics are read on the way and kept.
    pub(crate) fn next_menu_clip(&mut self) -> Option<Media> {
        let p = self.current.as_ref().filter(|p| p.kind == "menu" && p.bdj.is_none())?;
        let m = p.media.as_ref()?;
        if m.r#loop || m.still_sec < 0.0 {
            return None;
        }
        let mut ahead = self.nav.clone();
        let st = quietly(|| ahead.playlist_ended());
        if st.kind != StepKind::Play {
            return None;
        }
        let pl = st.playlist.clone()?;
        let it = pl.items.get(st.item)?;
        // As `present` tells a menu from a title.
        let graphics = if st.menu { self.load_menu(&st) } else { None };
        let on = graphics.as_ref().is_some_and(|m| !m.popup);
        let asked = self.asked.as_ref().is_some_and(|a| Arc::ptr_eq(a, &pl));
        if !on && (asked || !matches!(st.title, 0 | 0xffff)) {
            return None;
        }
        // Built as it will be then, with the registers as the disc leaves them.
        let now = std::mem::replace(&mut self.nav, ahead);
        let built = self.menu_media(&st, &pl, it);
        self.nav = now;
        built.ok().map(|(_, _, m)| m)
    }

    /// Fills `p.menu` with the current page of a menu. `popup` marks a menu the player shows only on
    /// its Menu key. Each view gets its own art key, so a page change under the same serial still
    /// refreshes the pictures.
    pub(crate) fn menu_view(&mut self, p: &mut Presentation, menu: &Arc<Menu>, popup: bool, rate: i32) {
        if self.menu.as_ref().is_none_or(|m| !Arc::ptr_eq(&m.menu, menu)) {
            let first = menu.pages.first();
            self.menu = Some(MenuState {
                menu: menu.clone(),
                page: 0,
                selected: first.map_or(NO_BUTTON, |p| p.default_selected),
                enabled: HashMap::new(),
                disabled: HashMap::new(),
                skip_effect: false,
            });
        }
        let psr = i64::from(self.nav.registers().psr[PSR_BUTTON]);
        let index_rate = self.disc.index.frame_rate;
        let sounds = self.disc.sounds().is_some();
        let Some(ms) = self.menu.as_mut() else { return };
        let Some(page) = menu.pages.get(ms.page) else { return };
        let buttons: Vec<&Button> = page.visible(&ms.enabled, &ms.disabled);
        if page.button(ms.selected).is_none() {
            // A page may name no default: the disc's last selection, if it is here.
            ms.selected = NO_BUTTON;
            for b in &buttons {
                if b.id == psr {
                    ms.selected = psr;
                }
            }
            if ms.selected == NO_BUTTON
                && let Some(b) = buttons.first()
            {
                ms.selected = b.id;
            }
        }
        let selected = ms.selected;
        let skip = std::mem::take(&mut ms.skip_effect);
        let page_idx = ms.page;
        let ids: Vec<i64> = buttons.iter().map(|b| b.id).collect();
        self.touch_menu_state();
        self.art_seq = self.art_seq % 999 + 1;
        let key = self.serial * 1000 + self.art_seq;
        self.menus
            .insert(key, Art { menu: menu.clone(), page: page_idx, buttons: ids, size: None, overlay: None, highlights: HashMap::new() });
        let floor = (self.serial - 4) * 1000;
        self.menus.retain(|k, _| *k >= floor);

        let mut m = MenuView {
            width: menu.width,
            height: menu.height,
            aspect: "16:9".to_string(),
            selected: selected + 1,
            art: key,
            has_overlay: true,
            has_highlights: true,
            buttons: Vec::new(),
            popup,
            in_title: popup,
            ..MenuView::default()
        };
        if menu.width > 0 && menu.height > 0 && menu.width * 3 == menu.height * 4 {
            m.aspect = "4:3".to_string();
        }
        if let Some(st) = &self.step
            && let Some(it) = st.playlist.as_ref().and_then(|pl| pl.items.get(st.item))
            && self.aspect_of(it) == "4:3"
        {
            m.aspect = "4:3".to_string();
        }
        if popup && menu.user_timeout > 0.0 {
            m.user_timeout_sec = menu.user_timeout;
        }
        m.has_sounds = sounds;
        if !skip {
            for e in &page.r#in.effects {
                m.in_effect.push(e.duration_sec);
            }
        }
        let fps = animation_fps(page, rate, index_rate);
        for b in buttons {
            let r = menu.rect(b);
            let mut bv = ButtonView {
                n: b.id + 1,
                x1: r.min_x,
                y1: r.min_y,
                x2: r.max_x,
                y2: r.max_y,
                up: reference(b.up),
                down: reference(b.down),
                left: reference(b.left),
                right: reference(b.right),
                auto: b.auto_action,
                lit: b.selected.start != NO_BUTTON,
                ..ButtonView::default()
            };
            if b.numeric_select != NO_BUTTON && b.numeric_select > 0 {
                bv.num = b.numeric_select;
            }
            if b.selected_sound != NO_SOUND {
                bv.sound_select = b.selected_sound + 1;
            }
            if b.activated_sound != NO_SOUND {
                bv.sound_press = b.activated_sound + 1;
            }
            let n = b.selected.frames();
            if n > 1 && fps > 0.0 {
                bv.frames = n;
                bv.fps = fps;
            }
            m.buttons.push(bv);
        }
        p.menu = Some(m);
    }

    /// Renders a menu page with every button in its normal state, one button's selected state, or one
    /// picture of the page's opening transition, as PNG: at `size` (the viewer's) when given, else at the menu's
    /// own. The pictures kept are of one size, the last asked for: a viewer whose size changes gets them redrawn.
    pub(crate) fn menu_art(&mut self, key: i64, kind: &str, n: i64, f: i64, size: Option<(u32, u32)>) -> Option<Vec<u8>> {
        let art = self.menus.get_mut(&key)?;
        let menu = art.menu.clone();
        if !drawable(&menu) {
            return None;
        }
        let size = draw_size(size, &menu);
        if art.size != size {
            (art.size, art.overlay) = (size, None);
            art.highlights.clear();
        }
        let page = menu.pages.get(art.page)?;
        match kind {
            "overlay" => {
                if art.overlay.is_none() {
                    let btns: Vec<&Button> = art.buttons.iter().filter_map(|id| page.button(*id)).collect();
                    art.overlay = encode(&at_size(menu.render(page, &btns, NO_BUTTON), size)?);
                }
                art.overlay.clone()
            }
            "highlight" => {
                if !(0..=256).contains(&f) {
                    return None;
                }
                let k = n * 1000 + f;
                if let Some(b) = art.highlights.get(&k) {
                    return Some(b.clone());
                }
                let id = art.buttons.iter().copied().find(|id| *id == n - 1)?;
                let b = page.button(id)?;
                let mut img = Nrgba::new(Rect::new(0, 0, menu.width, menu.height));
                menu.draw_frame(&mut img, page, b, ButtonState::Selected, f);
                let out = encode(&at_size(img, size)?)?;
                art.highlights.insert(k, out.clone());
                Some(out)
            }
            "effect" => {
                if n >= 0 && (n as usize) < page.r#in.effects.len() {
                    return encode(&at_size(menu.draw_effect(&page.r#in, n), size)?);
                }
                None
            }
            _ => None,
        }
    }
}
