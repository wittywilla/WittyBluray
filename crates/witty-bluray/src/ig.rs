// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Interactive graphics: a Blu-ray menu is an IG stream of pages, each a set of buttons with
//! pictures for their normal, selected and activated states, the buttons they lead to with the
//! arrow keys, and the commands they run. `load_menu` reads a stream; the player draws a page and
//! runs a button's commands through the navigator.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::bytes::Rd;
use crate::graphics::{
    ColorMatrix, CompObject, Nrgba, Object, OdsAssembler, Palette, Rect, SEG_END, SEG_ICS, SEG_ODS, SEG_PDS, Window, draw, matrix_for,
    parse_pds, split_segments,
};
use crate::mobj::Command;
use crate::transfer::MAX_PICTURE_SIDE;
use crate::{Error, Result};

/// One IG stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Menu {
    /// Frame width.
    pub width: i64,
    /// Frame height.
    pub height: i64,
    /// Popup menus (UIModel 1) stay hidden until the user's Popup key; always-on menus (0) show at
    /// once.
    pub popup: bool,
    /// The stream time (seconds, 0 = none) when the menu ends.
    pub timeout: f64,
    /// The stream time (seconds, 0 = none) when selection ends and the default activated button
    /// runs.
    pub selection_timeout: f64,
    /// How long a pop-up stays with no key pressed.
    pub user_timeout: f64,
    /// The pages.
    pub pages: Vec<Page>,
    pub(crate) palettes: HashMap<i64, Palette>,
    pub(crate) objects: HashMap<i64, Object>,
}

/// One menu page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// The page's id.
    pub id: i64,
    /// The viewer operations it forbids.
    pub uo_mask: u64,
    /// Button id, or `NO_BUTTON`.
    pub default_selected: i64,
    /// A button that runs when the selection times out, or `NO_BUTTON`.
    pub default_activated: i64,
    /// The palette its buttons use.
    pub palette: i64,
    /// Video frames per animation frame of the buttons' state animations (0 = no animation).
    pub animation_rate: i64,
    /// The button overlap groups.
    pub bogs: Vec<Bog>,
    /// The transition played as the page opens.
    pub r#in: EffectSequence,
    /// The transition played as the page closes.
    pub out: EffectSequence,
}

/// A page transition: a list of timed compositions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectSequence {
    /// The windows the effects draw into.
    pub windows: Vec<Window>,
    /// The steps.
    pub effects: Vec<Effect>,
}

/// One step of a transition: pictures placed in windows, for a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    /// How long the step lasts.
    pub duration_sec: f64,
    /// The palette it uses.
    pub palette: i64,
    /// The pictures.
    pub objects: Vec<CompObject>,
}

/// "None" in button references.
pub const NO_BUTTON: i64 = 0xffff;

/// A button overlap group: buttons that share a place on screen, of which one (the valid one) is
/// shown at a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Bog {
    /// The id of the button shown by default.
    pub default_valid: i64,
    /// The buttons.
    pub buttons: Vec<Button>,
}

/// One menu button.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Button {
    /// The button's id.
    pub id: i64,
    /// The number key that selects it, or `NO_BUTTON`.
    pub numeric_select: i64,
    /// It runs as soon as it is selected.
    pub auto_action: bool,
    /// Left edge.
    pub x: i64,
    /// Top edge.
    pub y: i64,
    /// The button above, by id, `NO_BUTTON` when none.
    pub up: i64,
    /// The button below.
    pub down: i64,
    /// The button to the left.
    pub left: i64,
    /// The button to the right.
    pub right: i64,
    /// Its pictures when idle.
    pub normal: StateImages,
    /// Its pictures when selected.
    pub selected: StateImages,
    /// Its pictures when activated.
    pub activated: StateImages,
    /// The sound id played when it is selected.
    pub selected_sound: i64,
    /// The sound id played when it is activated.
    pub activated_sound: i64,
    /// The commands it runs.
    pub commands: Vec<Command>,
}

/// The range of pictures of one button state (an animation from `start` to `end`; the player
/// shows the first).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateImages {
    /// First object id, `NO_BUTTON` when none.
    pub start: i64,
    /// Last object id, `NO_BUTTON` when none.
    pub end: i64,
    /// The animation loops.
    pub repeat: bool,
}

/// Which picture of a button to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    /// Idle.
    Normal,
    /// Selected.
    Selected,
    /// Activated.
    Activated,
}

/// Reads an IG stream. `read` is the stream's reader (see the `graphics` module docs): for
/// in-mux menus (the IG stream inside the title's clip) the caller limits it to a number of
/// packets (0 = the whole clip); menu clips are small and read whole.
pub fn load_menu<R>(read: R) -> Result<Menu>
where
    R: FnOnce(&mut dyn FnMut(&[u8], u64) -> bool) -> Result<()>,
{
    let mut m = Menu::default();
    let mut ods = OdsAssembler::new();
    let mut ics: Vec<u8> = Vec::new();
    let mut ics_done = false;
    let mut matrix = ColorMatrix::M709;
    let mut too_big: Option<Error> = None;
    let res = read(&mut |payload: &[u8], _pts: u64| {
        for s in split_segments(payload) {
            match s.typ {
                SEG_PDS => {
                    let (id, p) = parse_pds(s.data, matrix);
                    m.palettes.insert(id, p);
                }
                SEG_ODS => ods.feed(s.data),
                SEG_ICS => {
                    // 5 bytes of video descriptor, 3 of composition descriptor, 1 sequence
                    // descriptor, then the interactive composition, which may continue in
                    // further ICS segments.
                    if ics_done || s.data.len() < 9 {
                        continue;
                    }
                    m.width = i64::from(s.data[0]) << 8 | i64::from(s.data[1]);
                    m.height = i64::from(s.data[2]) << 8 | i64::from(s.data[3]);
                    if m.width > MAX_PICTURE_SIDE || m.height > MAX_PICTURE_SIDE {
                        too_big = Some(Error::other(format!("a menu of {}x{} can't be drawn", m.width, m.height)));
                        return false;
                    }
                    matrix = matrix_for(m.height);
                    let flags = s.data[8];
                    if flags & 0x80 != 0 {
                        ics.clear();
                    }
                    ics.extend_from_slice(&s.data[9..]);
                    if flags & 0x40 != 0 {
                        ics_done = true;
                    }
                }
                // The first display set (composition, palettes, pictures) is a whole menu; later
                // sets repeat it for players joining late.
                SEG_END if ics_done => return false,
                _ => {}
            }
        }
        true
    });
    if let Some(e) = too_big {
        return Err(e);
    }
    res?;
    if !ics_done {
        return Err(Error::other("no interactive composition in the stream"));
    }
    m.objects = ods.into_pictures();
    m.parse_ic(&ics)?;
    Ok(m)
}

impl Menu {
    pub(crate) fn parse_ic(&mut self, b: &[u8]) -> Result<()> {
        let mut r = Rd::new(b);
        let mut o: i64 = 3; // skip the length
        let flags = r.u8(o);
        o += 1;
        self.popup = flags & 0x40 != 0;
        if flags & 0x80 == 0 {
            // in-mux: timeouts in 90 kHz. Two 33-bit times, each in five bytes with seven bits to
            // spare.
            let mut at = |p: i64| (u64::from(r.u8(p) & 1) << 32 | u64::from(r.u32(p + 1))) as f64 / 90000.0;
            self.timeout = at(o);
            self.selection_timeout = at(o + 5);
            o += 10;
        }
        self.user_timeout = f64::from(u32::from(r.u8(o)) << 16 | u32::from(r.u8(o + 1)) << 8 | u32::from(r.u8(o + 2))) / 90000.0;
        o += 3;
        let n = i64::from(r.u8(o));
        o += 1;
        let mut i = 0;
        while i < n && !r.failed() {
            let mut p = Page { id: i64::from(r.u8(o)), uo_mask: r.u64(o + 2), ..Page::default() };
            o += 10;
            (p.r#in, o) = parse_effects(&mut r, o);
            (p.out, o) = parse_effects(&mut r, o);
            p.animation_rate = i64::from(r.u8(o));
            o += 1;
            p.default_selected = i64::from(r.u16(o));
            p.default_activated = i64::from(r.u16(o + 2));
            p.palette = i64::from(r.u8(o + 4));
            let nb = i64::from(r.u8(o + 5));
            o += 6;
            let mut j = 0;
            while j < nb && !r.failed() {
                let mut g = Bog { default_valid: i64::from(r.u16(o)), buttons: Vec::new() };
                let nbt = i64::from(r.u8(o + 2));
                o += 3;
                let mut k = 0;
                while k < nbt && !r.failed() {
                    let mut bt = Button {
                        id: i64::from(r.u16(o)),
                        numeric_select: i64::from(r.u16(o + 2)),
                        auto_action: r.u8(o + 4) & 0x80 != 0,
                        x: i64::from(r.u16(o + 5)),
                        y: i64::from(r.u16(o + 7)),
                        up: i64::from(r.u16(o + 9)),
                        down: i64::from(r.u16(o + 11)),
                        left: i64::from(r.u16(o + 13)),
                        right: i64::from(r.u16(o + 15)),
                        ..Button::default()
                    };
                    bt.normal =
                        StateImages { start: i64::from(r.u16(o + 17)), end: i64::from(r.u16(o + 19)), repeat: r.u8(o + 21) & 0x80 != 0 };
                    bt.selected_sound = i64::from(r.u8(o + 22));
                    bt.selected =
                        StateImages { start: i64::from(r.u16(o + 23)), end: i64::from(r.u16(o + 25)), repeat: r.u8(o + 27) & 0x80 != 0 };
                    bt.activated_sound = i64::from(r.u8(o + 28));
                    bt.activated = StateImages { start: i64::from(r.u16(o + 29)), end: i64::from(r.u16(o + 31)), repeat: false };
                    let nc = i64::from(r.u16(o + 33));
                    o += 35;
                    if nc > 10000 {
                        return Err(Error::parse(format!("button {} has {nc} commands", bt.id)));
                    }
                    let mut c = 0;
                    while c < nc && !r.failed() {
                        bt.commands.push(Command { op: r.u32(o), dst: r.u32(o + 4), src: r.u32(o + 8) });
                        o += 12;
                        c += 1;
                    }
                    g.buttons.push(bt);
                    k += 1;
                }
                p.bogs.push(g);
                j += 1;
            }
            self.pages.push(p);
            i += 1;
        }
        r.check().map_err(|e| Error::parse(format!("interactive composition: {e}")))
    }

    /// Paints one step of a transition on a full frame.
    pub fn draw_effect(&self, seq: &EffectSequence, i: i64) -> Nrgba {
        let mut img = Nrgba::new(Rect::new(0, 0, self.width, self.height));
        let Some(e) = usize::try_from(i).ok().and_then(|i| seq.effects.get(i)) else { return img };
        let Some(p) = self.palettes.get(&e.palette) else { return img };
        for ob in &e.objects {
            if let Some(o) = self.objects.get(&ob.object) {
                draw(&mut img, o, p, ob.x, ob.y, ob.cx, ob.cy, ob.cw, ob.ch);
            }
        }
        img
    }

    /// A page by id.
    pub fn page(&self, id: i64) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }

    /// A button's place on screen, from its picture.
    pub fn rect(&self, b: &Button) -> Rect {
        for st in [b.normal, b.selected, b.activated] {
            if let Some(o) = self.objects.get(&st.start)
                && st.start != NO_BUTTON
            {
                return Rect::new(b.x, b.y, b.x + o.width, b.y + o.height);
            }
        }
        Rect::new(b.x, b.y, b.x, b.y)
    }

    /// Paints one button in a state into `img` (the menu's full frame): the first picture of the
    /// state's animation.
    pub fn draw(&self, img: &mut Nrgba, page: &Page, b: &Button, state: ButtonState) -> bool {
        self.draw_frame(img, page, b, state, 0)
    }

    /// Paints picture `frame` of a button state's animation (frames wrap, so a looping highlight
    /// can be drawn for any frame number).
    pub fn draw_frame(&self, img: &mut Nrgba, page: &Page, b: &Button, state: ButtonState, frame: i64) -> bool {
        let mut st = b.normal;
        match state {
            ButtonState::Selected => {
                if b.selected.start != NO_BUTTON {
                    st = b.selected;
                }
            }
            ButtonState::Activated => {
                if b.activated.start != NO_BUTTON {
                    st = b.activated;
                } else if b.selected.start != NO_BUTTON {
                    st = b.selected;
                }
            }
            ButtonState::Normal => {}
        }
        let n = st.frames();
        if n == 0 {
            return false;
        }
        let Some(o) = self.objects.get(&(st.start + frame % n)) else { return false };
        let Some(p) = self.palettes.get(&page.palette) else { return false };
        draw(img, o, p, b.x, b.y, 0, 0, 0, 0);
        true
    }

    /// Draws a whole page with one button selected. Buttons are those `Page::visible` returns; the
    /// result is transparent where there are no buttons.
    pub fn render(&self, page: &Page, buttons: &[&Button], selected: i64) -> Nrgba {
        let mut img = Nrgba::new(Rect::new(0, 0, self.width, self.height));
        for b in buttons {
            let state = if b.id == selected { ButtonState::Selected } else { ButtonState::Normal };
            self.draw(&mut img, page, b, state);
        }
        img
    }

    /// How many pictures the stream carried (for diagnostics).
    pub fn objects(&self) -> usize {
        self.objects.len()
    }

    /// How many palettes the stream carried (for diagnostics).
    pub fn palettes(&self) -> usize {
        self.palettes.len()
    }
}

/// Reads an effect sequence.
fn parse_effects(r: &mut Rd<'_>, mut o: i64) -> (EffectSequence, i64) {
    let mut seq = EffectSequence::default();
    let nw = i64::from(r.u8(o));
    o += 1;
    let mut i = 0;
    while i < nw && !r.failed() {
        seq.windows.push(Window {
            id: i64::from(r.u8(o)),
            x: i64::from(r.u16(o + 1)),
            y: i64::from(r.u16(o + 3)),
            w: i64::from(r.u16(o + 5)),
            h: i64::from(r.u16(o + 7)),
        });
        i += 1;
        o += 9;
    }
    let ne = i64::from(r.u8(o));
    o += 1;
    let mut i = 0;
    while i < ne && !r.failed() {
        let d = u32::from(r.u8(o)) << 16 | u32::from(r.u8(o + 1)) << 8 | u32::from(r.u8(o + 2));
        let mut e = Effect { duration_sec: f64::from(d) / 90000.0, palette: i64::from(r.u8(o + 3)), objects: Vec::new() };
        let no = i64::from(r.u8(o + 4));
        o += 5;
        let mut j = 0;
        while j < no && !r.failed() {
            let f = r.u8(o + 3);
            let mut ob = CompObject {
                object: i64::from(r.u16(o)),
                window: i64::from(r.u8(o + 2)),
                forced: f & 0x40 != 0,
                x: i64::from(r.u16(o + 4)),
                y: i64::from(r.u16(o + 6)),
                ..CompObject::default()
            };
            if f & 0x80 != 0 {
                ob.cx = i64::from(r.u16(o + 8));
                ob.cy = i64::from(r.u16(o + 10));
                ob.cw = i64::from(r.u16(o + 12));
                ob.ch = i64::from(r.u16(o + 14));
                o += 16;
            } else {
                o += 8;
            }
            e.objects.push(ob);
            j += 1;
        }
        seq.effects.push(e);
        i += 1;
    }
    (seq, o)
}

impl Page {
    /// A button on the page.
    pub fn button(&self, id: i64) -> Option<&Button> {
        self.bogs.iter().flat_map(|g| g.buttons.iter()).find(|b| b.id == id)
    }

    /// The buttons shown on the page: each group's valid button, as the group defaults say,
    /// overridden by `enabled` (button ids enabled by ENABLE_BUTTON) and `disabled` (disabled
    /// ones).
    pub fn visible(&self, enabled: &HashMap<i64, bool>, disabled: &HashMap<i64, bool>) -> Vec<&Button> {
        let on = |m: &HashMap<i64, bool>, id: i64| m.get(&id).copied().unwrap_or(false);
        let mut out = Vec::new();
        for g in &self.bogs {
            let mut pick = None;
            for (j, b) in g.buttons.iter().enumerate() {
                if on(enabled, b.id) && !on(disabled, b.id) {
                    pick = Some(j);
                    break;
                }
            }
            if pick.is_none() {
                for (j, b) in g.buttons.iter().enumerate() {
                    if b.id == g.default_valid && !on(disabled, b.id) {
                        pick = Some(j);
                    }
                }
            }
            if let Some(j) = pick {
                out.push(&g.buttons[j]);
            }
        }
        out
    }
}

impl StateImages {
    /// How many pictures a button state animates through (0 = none).
    pub fn frames(&self) -> i64 {
        if self.start == NO_BUTTON || self.end < self.start {
            return 0;
        }
        (self.end - self.start + 1).min(256)
    }
}

impl crate::open::Disc {
    /// Reads and decodes the menu (IG) stream `pid` of a clip. `limit` is the packet to stop at
    /// (0 = the whole clip); menu clips are small and read whole.
    pub fn load_menu(&self, clip: &str, pid: u16, limit: u32) -> Result<Menu> {
        if self.clip(clip).is_none() {
            return Err(Error::other(format!("clip {clip}: no clip information")));
        }
        load_menu(|f| self.read_pid(clip, pid, 0, limit, f))
    }
}
