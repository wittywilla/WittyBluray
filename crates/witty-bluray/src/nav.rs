// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The navigator: it runs the disc's program (first play, titles, menus) through the VM and tells
//! the player what to play, the way a hardware player's firmware does. The player reports back
//! when a playlist ends or the user presses a menu button, and gets the next step.
//!
//! A [`Step`] is "play this playlist from here" (with its menu, if it has one), "stop", or "this
//! is a BD-J program". The player plays a playlist's items in order unless the step says
//! `item_only` (chapters are the playlist's marks).

use std::fmt;
use std::sync::Arc;

use witty_disc_session::log::{NAV, note, quietly};

use crate::index::{IndexObject, ObjectKind};
use crate::mobj::Command;
use crate::mpls::{PlayItem, Playlist, Stream, UO_MENU_CALL};
use crate::open::Disc;
use crate::vm::{
    Effects, Group, NavTimer, PSR_ANGLE, PSR_AUDIO, PSR_AUDIO_LANG, PSR_BACKUP_BUTTON, PSR_BACKUP_CHAPTER, PSR_BACKUP_ITEM,
    PSR_BACKUP_PAGE, PSR_BACKUP_PLAYLIST, PSR_BACKUP_STYLE, PSR_BACKUP_TIME, PSR_BACKUP_TITLE, PSR_BUTTON, PSR_CHAPTER, PSR_IG_STREAM,
    PSR_NAV_TIMER, PSR_PAGE, PSR_PG, PSR_PG_LANG, PSR_PLAY_ITEM, PSR_PLAYLIST, PSR_SECONDARY, PSR_STYLE, PSR_TIME, PSR_TITLE,
    RegisterOptions, Registers, ResultKind, RunOptions, RunResult, decode, pack_lang,
};

/// What the player should do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum StepKind {
    /// Play a playlist.
    Play,
    /// Stop.
    #[default]
    Stop,
    /// A BD-J object (`Step::bdj` names it): run it if the player can, else fall back to the
    /// main feature.
    Unsupported,
    /// Nothing changes (a button only changed menu state).
    Stay,
}

impl StepKind {
    /// The kind's name (`play`, `stop`, `unsupported`, `stay`).
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::Play => "play",
            StepKind::Stop => "stop",
            StepKind::Unsupported => "unsupported",
            StepKind::Stay => "stay",
        }
    }
}

impl fmt::Display for StepKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The navigator's instruction to the player.
#[derive(Debug, Clone, Default)]
pub struct Step {
    /// What to do.
    pub kind: StepKind,
    /// Why, in words.
    pub reason: String,
    /// The playlist to play (`StepKind::Play`).
    pub playlist: Option<Arc<Playlist>>,
    /// Where to start: the play item index.
    pub item: usize,
    /// And the time in it (45 kHz ticks, in the clip's time base); 0 = the item's IN.
    pub time: u32,
    /// Play just this item, then report `playlist_ended`; the navigator says which item comes
    /// next. Set for random and shuffle playlists, items with a still, and playlists whose items
    /// do not share one set of streams.
    pub item_only: bool,
    /// How long the picture holds after what this step plays: 0 = not at all, -1 = until the
    /// viewer acts.
    pub still_sec: f64,
    /// Set when the playlist has an IG (menu graphics) stream.
    pub menu: bool,
    /// The menu stream's PID.
    pub ig_pid: u16,
    /// The clip the menu comes from when it is in a sub-path; empty when the IG stream is in the
    /// play item's own clip.
    pub ig_clip: String,
    /// PSR4 at this step (0xffff during first play).
    pub title: i64,
    /// The movie object that asked for this.
    pub object: i64,
    /// What the commands that ran asked the player to do besides.
    pub effects: Option<Effects>,
    /// The BD-J object of a `StepKind::Unsupported` step.
    pub bdj: String,
}

impl Step {
    fn of(kind: StepKind, reason: impl Into<String>) -> Self {
        Step { kind, reason: reason.into(), ..Step::default() }
    }

    fn stop(reason: impl Into<String>) -> Self {
        Self::of(StepKind::Stop, reason)
    }

    /// A step that changes nothing and is not an object to run on (`object` -1).
    fn stay(reason: &str) -> Self {
        Step { kind: StepKind::Stay, reason: reason.into(), object: -1, ..Step::default() }
    }
}

/// Configures the player the navigator simulates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NavOptions {
    /// The player's registers.
    pub registers: RegisterOptions,
}

/// The one thing a disc can suspend: a movie object to come back to. `playing` says it was
/// suspended inside a PLAY_PL (a menu call during the film), so coming back continues the playlist
/// rather than the next command.
#[derive(Debug, Clone, Copy)]
struct Frame {
    object: i64,
    pc: i64,
    playing: bool,
}

#[derive(Clone)]
struct NavState {
    regs: Registers,
    /// The movie object whose command is suspended by a playing playlist (-1 = none).
    obj: i64,
    pc: i64,
    /// CALL_OBJECT, CALL_TITLE or a menu call: one level only.
    suspended: Option<Frame>,
    title: i64,
    timer: Option<NavTimer>,
    // The playlist playing, for random and item-by-item playback.
    pl: Option<Arc<Playlist>>,
    item: usize,
    played: Vec<bool>,
    left: i64,
    item_only: bool,
}

/// Runs a disc.
pub struct Nav {
    d: Arc<Disc>,
    st: NavState,
    /// Programs running inside one another, see `run`.
    depth: usize,
}

/// How deep a title's program may jump into another title's before something plays. Real discs go one or two
/// deep (first play, then a menu or the film); each level is a stack frame, so a loop must stop well short of
/// the stack's end.
const MAX_PROGRAM_DEPTH: usize = 16;

impl Clone for Nav {
    /// Copies the navigator, to explore a disc without disturbing it.
    fn clone(&self) -> Self {
        Nav { d: self.d.clone(), st: self.st.clone(), depth: 0 }
    }
}

impl fmt::Debug for Nav {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Nav").field("title", &self.st.title).field("obj", &self.st.obj).finish_non_exhaustive()
    }
}

impl Nav {
    /// Makes a navigator for the disc. An Ultra HD disc gets an Ultra HD player: such discs ask,
    /// and refuse to start on anything else.
    pub fn new(d: Arc<Disc>, mut o: NavOptions) -> Self {
        if d.index.version.as_str() >= "0300" {
            o.registers.uhd = true;
        }
        let st = NavState {
            regs: Registers::new(&o.registers),
            obj: -1,
            pc: 0,
            suspended: None,
            title: 0xffff,
            timer: None,
            pl: None,
            item: 0,
            played: Vec::new(),
            left: 0,
            item_only: false,
        };
        Nav { d, st, depth: 0 }
    }

    /// The player's registers (to read).
    pub fn registers(&self) -> &Registers {
        &self.st.regs
    }

    /// The player's registers, to set (stream choices go through `set_audio` and friends).
    pub fn registers_mut(&mut self) -> &mut Registers {
        &mut self.st.regs
    }

    /// Begins as if the disc were just inserted: the first-play object.
    pub fn start(&mut self) -> Step {
        self.st.title = 0xffff;
        self.st.regs.psr[PSR_TITLE] = 0xffff;
        let o = self.d.index.first_play.clone();
        self.run_index_object(&o, "first play")
    }

    /// Called by the player when the playlist of the last `Step` has played to its end: the
    /// disc's program continues after PLAY_PL.
    pub fn playlist_ended(&mut self) -> Step {
        if let Some(st) = self.next_item() {
            return st;
        }
        self.st.pl = None;
        if self.st.obj < 0 {
            return Step::stop("the playlist ended and nothing follows it");
        }
        self.run(self.st.obj, self.st.pc)
    }

    /// Says whether the disc's program starts this same playlist again when it ends. Such a menu
    /// plays as one seamless loop; anything else (a menu that moves on by itself) must be reported
    /// as ended.
    pub fn loops_at_end(&self, st: Option<&Step>) -> bool {
        let Some(st) = st else { return false };
        let Some(pl) = &st.playlist else { return false };
        if st.item_only {
            return false;
        }
        let next = quietly(|| self.clone().playlist_ended());
        next.kind == StepKind::Play
            && next.playlist.as_ref().is_some_and(|p| Arc::ptr_eq(p, pl))
            && next.item == st.item
            && next.time == st.time
    }

    /// Moves within an item-by-item playlist (a slideshow), one way or the other; `None` when the
    /// playlist does not play that way or has no such item.
    pub fn skip_item(&mut self, delta: i64) -> Option<Step> {
        let pl = self.st.pl.clone()?;
        if !self.st.item_only || pl.playback_type >= 2 {
            return None;
        }
        let i = self.st.item as i64 + delta;
        if i < 0 || i >= pl.items.len() as i64 {
            return None;
        }
        Some(self.play_step(&pl, i as usize, 0, ""))
    }

    /// Runs a menu button's commands (from the IG stream). A button may change the menu (page,
    /// selected button), start another playlist, end the menu (TERMINATE_PL) or jump elsewhere.
    pub fn press_button(&mut self, cmds: &[Command]) -> Step {
        let mut fx = Effects::default();
        let res = self.st.regs.run(cmds, 0, RunOptions { button: true, ..RunOptions::default() }, Some(&mut fx));
        note(NAV, || format!("the button's commands: {}", what_ran(&res)));
        if res.kind == ResultKind::End {
            // A button's commands ran out (or it had none): the menu stays as it is.
            self.note_timer(&fx);
            return Step { kind: StepKind::Stay, object: -1, effects: Some(fx), ..Step::default() };
        }
        let mut st = self.apply(&res, self.st.obj, &fx);
        if st.kind == StepKind::Stay && st.object >= 0 {
            // JUMP_OBJECT or CALL_OBJECT: the disc's program goes on there.
            st = self.run(st.object, st.item as i64);
        }
        if st.kind == StepKind::Stay || st.effects.is_none() {
            st.effects = Some(fx);
        }
        st
    }

    /// Records the page and button on show, which a disc's commands read to find out what was
    /// pressed.
    pub fn set_menu_state(&mut self, page: u32, button: u32) {
        self.st.regs.psr[PSR_PAGE] = page;
        self.st.regs.psr[PSR_BUTTON] = button;
    }

    /// Says whether the disc lets the viewer call the menu now: the movie object or the playing
    /// playlist and item can forbid it.
    pub fn menu_allowed(&self) -> bool {
        let o = self.st.obj;
        if o >= 0 && self.d.movie_objects.get(o as usize).is_some_and(|m| m.menu_call_mask) {
            return false;
        }
        !self.forbids(UO_MENU_CALL)
    }

    /// Says whether the playing playlist or item forbids a user operation (a `UO_*` constant).
    pub fn forbids(&self, uo: u64) -> bool {
        let Some(pl) = &self.st.pl else { return false };
        if pl.uo_mask & uo != 0 {
            return true;
        }
        let i = self.st.regs.psr[PSR_PLAY_ITEM] as usize;
        pl.items.get(i).is_some_and(|it| it.uo_mask & uo != 0)
    }

    /// The user's Menu key: the top menu. When the disc's program means the playing object to be
    /// resumed (its resume-intention flag), it is suspended so RESUME can return; otherwise it
    /// ends here. A disc that masks the key sees nothing happen.
    pub fn menu_call(&mut self) -> Step {
        if !self.menu_allowed() {
            return Step::stay("the disc does not allow the menu here");
        }
        let o = self.st.obj;
        if o >= 0 && self.st.pl.is_some() {
            self.st.suspended = None;
            if self.d.movie_objects.get(o as usize).is_some_and(|m| m.resume_intention) {
                self.st.suspended = Some(Frame { object: o, pc: self.st.pc, playing: true });
                self.backup();
            }
            self.st.obj = -1;
        }
        self.st.pl = None;
        self.title_zero()
    }

    /// Returns to what a call or menu call suspended.
    pub fn resume(&mut self) -> Step {
        let Some(f) = self.st.suspended.take() else {
            return Step::stay("nothing to resume");
        };
        self.restore();
        if !f.playing {
            return self.run(f.object, f.pc);
        }
        self.st.obj = f.object;
        self.st.pc = f.pc;
        let r = &self.st.regs;
        let Some(pl) = self.playlist_of(i64::from(r.psr[PSR_PLAYLIST])) else {
            return self.run(f.object, f.pc);
        };
        let mut item = r.psr[PSR_PLAY_ITEM] as usize;
        let t = r.psr[PSR_TIME];
        if item >= pl.items.len() {
            item = 0;
        }
        self.play_step(&pl, item, t, "resume")
    }

    /// Keeps the playback position across a suspension. General registers and the stream choices
    /// are not touched: a setup menu changes them, and they must stay changed on the way back.
    fn backup(&mut self) {
        let r = &mut self.st.regs.psr;
        r.copy_within(PSR_TITLE..=PSR_TIME, PSR_BACKUP_TITLE);
        r.copy_within(PSR_BUTTON..=PSR_STYLE, PSR_BACKUP_BUTTON);
    }

    fn restore(&mut self) {
        let r = &mut self.st.regs.psr;
        r.copy_within(PSR_BACKUP_TITLE..=PSR_BACKUP_TIME, PSR_TITLE);
        r.copy_within(PSR_BACKUP_BUTTON..=PSR_BACKUP_STYLE, PSR_BUTTON);
        self.st.title = i64::from(r[PSR_TITLE]);
        self.clear_backup();
    }

    fn clear_backup(&mut self) {
        let r = &mut self.st.regs.psr;
        r[PSR_BACKUP_TITLE] = 0xffff;
        r[PSR_BACKUP_CHAPTER] = 0xffff;
        r[PSR_BACKUP_PLAYLIST] = 0;
        r[PSR_BACKUP_ITEM] = 0;
        r[PSR_BACKUP_TIME] = 0;
        r[PSR_BACKUP_BUTTON] = 0xffff;
        r[PSR_BACKUP_PAGE] = 0;
        r[PSR_BACKUP_STYLE] = 0xff;
    }

    /// Starts a title from the title list (1-based), as the user's title search does.
    pub fn play_title(&mut self, t: i64) -> Step {
        self.st.suspended = None;
        self.st.obj = -1;
        self.st.pl = None;
        self.clear_backup();
        self.jump_title(t)
    }

    /// Plays a playlist directly, outside the disc's program: for "play the movie" from a
    /// library, and for discs whose program needs BD-J. When the playlist ends, nothing follows
    /// (`playlist_ended` stops).
    pub fn play_playlist(&mut self, pl: &Arc<Playlist>, item: usize, t: u32) -> Step {
        self.st.obj = -1;
        self.st.suspended = None;
        self.st.pl = None;
        let d = self.d.clone();
        for ti in &d.index.titles {
            if ti.object.kind == ObjectKind::Hdmv && self.plays_playlist(ti.object.movie_object as i64, i64::from(pl.number)) {
                self.st.title = i64::from(ti.number);
                self.st.regs.psr[PSR_TITLE] = ti.number as u32;
                break;
            }
        }
        let item = if item >= pl.items.len() { 0 } else { item };
        self.play_step(pl, item, t, "")
    }

    /// Says whether a movie object's commands name the playlist.
    fn plays_playlist(&self, obj: i64, playlist: i64) -> bool {
        let Some(m) = usize::try_from(obj).ok().and_then(|o| self.d.movie_objects.get(o)) else {
            return false;
        };
        m.commands.iter().any(|&c| {
            let i = decode(c);
            i.group == Group::Branch && i.sub == 2 && i.opt <= 2 && i.imm_dst && i64::from(i.dst) == playlist
        })
    }

    /// Tells the navigator where playback is, for resume and the disc's own program (PSR8).
    pub fn set_time(&mut self, item: u32, t: u32) {
        self.st.regs.psr[PSR_PLAY_ITEM] = item;
        self.st.regs.psr[PSR_TIME] = t;
    }

    /// Records the chapter the player is in (1-based).
    pub fn set_chapter(&mut self, c: u32) {
        self.st.regs.psr[PSR_CHAPTER] = c;
    }

    /// Records the user's audio choice (1-based).
    pub fn set_audio(&mut self, s: u32) {
        self.st.regs.psr[PSR_AUDIO] = s;
    }

    /// Records the user's subtitle choice (1-based; a stream of 0 hides subtitles).
    pub fn set_subtitle(&mut self, s: u32, shown: bool) {
        self.st.regs.set_pg(s, shown);
    }

    /// Shows a subtitle stream of picture in picture (1-based, numbered on after the film's own) in place of the
    /// film's, or none.
    pub fn set_pip_subtitle(&mut self, n: Option<u32>) {
        let r = &mut self.st.regs.psr[PSR_PG];
        *r = match n {
            Some(n) => *r & !0x0fff_0000 | (n & 0xfff) << 16 | 1 << 30,
            None => *r & !(1 << 30),
        };
    }

    /// Mixes in a secondary audio stream (1-based), or none.
    pub fn set_secondary_audio(&mut self, n: Option<u32>) {
        let r = &mut self.st.regs.psr[PSR_SECONDARY];
        *r = match n {
            Some(n) => *r & !0xff | n & 0xff | 1 << 30,
            None => *r & !(1 << 30),
        };
    }

    /// Shows a secondary video stream (1-based), or none.
    pub fn set_secondary_video(&mut self, n: Option<u32>) {
        let r = &mut self.st.regs.psr[PSR_SECONDARY];
        *r = match n {
            Some(n) => *r & !0xff00 | (n & 0xff) << 8 | 1 << 31,
            None => *r & !(1 << 31),
        };
    }

    /// Records the angle the player shows (1-based).
    pub fn set_angle(&mut self, a: u32) {
        self.st.regs.psr[PSR_ANGLE] = a;
    }

    /// The navigation timer running now, if any. The player starts its clock when this changes
    /// and calls `nav_timer_fired` when it runs out.
    pub fn timer(&self) -> Option<NavTimer> {
        self.st.timer
    }

    /// Called by the player when the SET_NV_TIMER timeout of the last `Step` has passed with no
    /// user action.
    pub fn nav_timer_fired(&mut self) -> Step {
        let t = self.st.timer.take();
        self.st.regs.psr[PSR_NAV_TIMER] = 0;
        let Some(t) = t else {
            return Step { kind: StepKind::Stay, object: -1, ..Step::default() };
        };
        self.st.obj = -1;
        self.st.pl = None;
        self.run(t.object, 0)
    }

    // ---------------------------------------------------------------- internals

    fn playlist_of(&self, n: i64) -> Option<Arc<Playlist>> {
        i32::try_from(n).ok().and_then(|n| self.d.playlist(n)).cloned()
    }

    fn run_index_object(&mut self, o: &IndexObject, what: &str) -> Step {
        match o.kind {
            ObjectKind::Hdmv => self.run(o.movie_object as i64, 0),
            ObjectKind::Bdj => Step {
                kind: StepKind::Unsupported,
                bdj: o.bdj_name.clone(),
                reason: format!("{what} is a BD-J (Java) program ({})", o.bdj_name),
                title: self.st.title,
                ..Step::default()
            },
            ObjectKind::None => Step::stop(format!("{what} has no program")),
        }
    }

    /// The top menu, keeping what a menu call suspended.
    fn title_zero(&mut self) -> Step {
        self.st.title = 0;
        self.st.regs.psr[PSR_TITLE] = 0;
        let o = self.d.index.top_menu.clone();
        self.run_index_object(&o, "the top menu")
    }

    fn jump_title(&mut self, t: i64) -> Step {
        let d = self.d.clone();
        let titles = &d.index.titles;
        if t == 0 {
            return self.title_zero();
        }
        if t == 0xffff {
            return self.start();
        }
        if t >= 1 && t <= titles.len() as i64 {
            self.st.title = t;
            self.st.regs.psr[PSR_TITLE] = t as u32;
            return self.run_index_object(&titles[t as usize - 1].object, &format!("title {t}"));
        }
        Step::stop(format!("the disc jumped to title {t}, which it does not have"))
    }

    /// Executes a movie object from `pc`, following jumps and calls, until something plays or
    /// everything stops.
    fn run(&mut self, obj: i64, pc: i64) -> Step {
        // Jumping to a title runs that title's object from inside this one. A disc whose program
        // jumps to itself would go on until the stack overflowed, which ends the whole process
        // and can't be recovered from.
        if self.depth >= MAX_PROGRAM_DEPTH {
            return Step::stop("the disc's program jumped between titles without playing anything");
        }
        self.depth += 1;
        let st = self.run_hops(obj, pc);
        self.depth -= 1;
        st
    }

    fn run_hops(&mut self, mut obj: i64, mut pc: i64) -> Step {
        let d = self.d.clone();
        for _ in 0..64 {
            let Some(m) = usize::try_from(obj).ok().and_then(|o| d.movie_objects.get(o)) else {
                return Step::stop(format!("the disc jumped to movie object {obj}, which it does not have"));
            };
            let mut fx = Effects::default();
            let res = self.st.regs.run(&m.commands, pc, RunOptions::default(), Some(&mut fx));
            note(NAV, || format!("movie object {obj} from command {pc}: {}", what_ran(&res)));
            let st = self.apply(&res, obj, &fx);
            if st.kind == StepKind::Stay && st.object >= 0 {
                obj = st.object; // apply asks to keep running elsewhere
                pc = st.item as i64;
                continue;
            }
            return st;
        }
        Step::stop("the disc's program jumped between objects without playing anything")
    }

    fn note_timer(&mut self, fx: &Effects) {
        if let Some(t) = fx.nav_timer {
            self.st.timer = Some(t);
        } else if fx.nav_timer_off {
            self.st.timer = None;
        }
    }

    /// Turns a VM result into a step. A `Stay` with `object >= 0` means "continue running that
    /// object at `item` (as pc)".
    fn apply(&mut self, res: &RunResult, obj: i64, fx: &Effects) -> Step {
        self.note_timer(fx);
        match res.kind {
            ResultKind::Error => Step::stop(res.err.clone().unwrap_or_default()),
            ResultKind::End => {
                // An object that ends without jumping ends playback (discs always jump; a
                // button's command list ending just leaves the menu as is). What is suspended
                // stays suspended: nothing resumes by itself.
                if obj == self.st.obj && self.st.obj >= 0 {
                    return Step { kind: StepKind::Stay, object: -1, effects: Some(fx.clone()), ..Step::default() };
                }
                self.st.obj = -1;
                Step::stop("the disc's program ended")
            }
            ResultKind::JumpObject => {
                self.st.obj = -1;
                Step { kind: StepKind::Stay, object: res.object, item: 0, ..Step::default() }
            }
            ResultKind::JumpTitle => {
                self.st.obj = -1;
                self.st.pl = None;
                self.st.suspended = None;
                self.clear_backup();
                self.jump_title(res.title)
            }
            ResultKind::CallObject => {
                self.suspend(obj, res.pc);
                self.st.obj = -1;
                Step { kind: StepKind::Stay, object: res.object, item: 0, ..Step::default() }
            }
            ResultKind::CallTitle => {
                self.suspend(obj, res.pc);
                self.st.obj = -1;
                self.jump_title(res.title)
            }
            ResultKind::Resume => {
                if self.st.suspended.is_some() {
                    return self.resume();
                }
                Step::stop("RESUME with nothing to resume")
            }
            ResultKind::Play => {
                let Some(pl) = self.playlist_of(res.playlist) else {
                    return Step::stop(format!("the disc asked for playlist {:05}, which it does not have", res.playlist));
                };
                self.st.obj = obj;
                self.st.pc = res.pc;
                let (mut item, mut t) = (0usize, 0u32);
                if res.item >= 0 && (res.item as usize) < pl.items.len() {
                    item = res.item as usize;
                }
                if let Some(m) = mark_at(&pl, res.mark) {
                    item = m.item;
                    t = m.time;
                }
                self.st.pl = None; // a new playlist, even if it is the same one again
                self.play_step(&pl, item, t, "")
            }
            ResultKind::Terminate => {
                // The menu's playlist stops; the suspended object continues.
                self.st.pl = None;
                if self.st.obj < 0 {
                    return Step::stop("the playlist ended");
                }
                self.run(self.st.obj, self.st.pc)
            }
            ResultKind::LinkItem | ResultKind::LinkMark => {
                let Some(pl) = self.playlist_of(i64::from(self.st.regs.psr[PSR_PLAYLIST])) else {
                    return Step::stop("LINK with no playlist playing");
                };
                let (mut item, mut t) = (0usize, 0u32);
                if res.kind == ResultKind::LinkItem && res.item >= 0 && (res.item as usize) < pl.items.len() {
                    item = res.item as usize;
                }
                if res.kind == ResultKind::LinkMark
                    && let Some(m) = mark_at(&pl, res.mark)
                {
                    item = m.item;
                    t = m.time;
                }
                self.play_step(&pl, item, t, "")
            }
        }
    }

    /// Remembers one object to come back to. A second call replaces the first, as the format has
    /// only one level; if a playlist is playing the call goes ahead without a way back.
    fn suspend(&mut self, obj: i64, pc: i64) {
        if self.st.obj >= 0 && self.st.pl.is_some() {
            return;
        }
        self.st.suspended = Some(Frame { object: obj, pc, playing: false });
        self.backup();
    }

    /// What follows an item played alone, or `None` when the playlist is finished.
    fn next_item(&mut self) -> Option<Step> {
        let pl = self.st.pl.clone()?;
        if !self.st.item_only {
            return None;
        }
        if pl.playback_type < 2 {
            if self.st.item + 1 < pl.items.len() {
                let i = self.st.item + 1;
                return Some(self.play_step(&pl, i, 0, ""));
            }
            return None;
        }
        if self.st.left <= 0 {
            return None;
        }
        let i = self.pick_item(&pl);
        Some(self.play_step(&pl, i, 0, ""))
    }

    /// Draws the next item of a random playlist; a shuffle plays each item once before any
    /// repeats.
    fn pick_item(&mut self, pl: &Playlist) -> usize {
        let num = pl.items.len() as u32;
        if pl.playback_type == 3 {
            let mut free = self.st.played.iter().filter(|p| !**p).count();
            if free == 0 {
                self.st.played = vec![false; num as usize];
                free = num as usize;
            }
            let mut k = i64::from(self.st.regs.random(free as u32)) - 1;
            for (i, &p) in self.st.played.iter().enumerate() {
                if p {
                    continue;
                }
                if k == 0 {
                    return i;
                }
                k -= 1;
            }
        }
        (self.st.regs.random(num) - 1) as usize
    }

    /// Applies the player's own stream choice when a play item starts: a stream number the item
    /// does not have (or none yet) is replaced by the viewer's preferred language, else the first
    /// stream. Whether subtitles show is the disc's or the viewer's decision and stays as it is.
    fn select_streams(&mut self, it: &PlayItem) {
        let r = &mut self.st.regs.psr;
        if !it.audio.is_empty() {
            let a = r[PSR_AUDIO] as usize;
            if a < 1 || a > it.audio.len() {
                r[PSR_AUDIO] = pick_lang(&it.audio, r[PSR_AUDIO_LANG]) as u32 + 1;
            }
        }
        if !it.pg.is_empty() {
            let g = (r[PSR_PG] & 0xfff) as usize;
            if g < 1 || g > it.pg.len() {
                r[PSR_PG] = (r[PSR_PG] & !0xfff) | (pick_lang(&it.pg, r[PSR_PG_LANG]) as u32 + 1);
            }
        }
        if !it.ig.is_empty() {
            let g = r[PSR_IG_STREAM] as usize;
            if g < 1 || g > it.ig.len() {
                r[PSR_IG_STREAM] = 1;
            }
        }
        let a = r[PSR_ANGLE] as usize;
        if a < 1 || a > it.angles.len() {
            r[PSR_ANGLE] = 1;
        }
    }

    fn play_step(&mut self, pl: &Arc<Playlist>, mut item: usize, t: u32, reason: &str) -> Step {
        if !self.st.pl.as_ref().is_some_and(|p| Arc::ptr_eq(p, pl)) {
            // A playlist starts: an item the disc named plays first, then the rest.
            self.st.played = vec![false; pl.items.len()];
            self.st.left = i64::from(pl.playback_count);
            if self.st.left <= 0 {
                self.st.left = pl.items.len() as i64;
            }
            if pl.playback_type >= 2 && item == 0 && t == 0 && !pl.items.is_empty() {
                item = self.pick_item(pl);
            }
        }
        self.st.pl = Some(pl.clone());
        self.st.item = item;
        self.st.item_only = plays_item_by_item(pl);
        if let Some(p) = self.st.played.get_mut(item) {
            *p = true;
        }
        self.st.left -= 1;
        let r = &mut self.st.regs.psr;
        r[PSR_PLAYLIST] = pl.number as u32;
        r[PSR_PLAY_ITEM] = item as u32;
        r[PSR_TIME] = t;
        let mut at = t;
        if let Some(it) = pl.items.get(item)
            && at < it.in_
        {
            at = it.in_; // time 0 means the item's start
        }
        r[PSR_CHAPTER] = chapter_at(pl, item, at);
        note(NAV, || {
            let title = match self.st.title {
                0 => "the top menu".to_string(),
                0xffff => "first play".to_string(),
                n => format!("title {n}"),
            };
            format!("{title} plays playlist {:05}, item {item}, from {:.1} s of its clip", pl.number, f64::from(at) / 45000.0)
        });
        let mut st = Step {
            kind: StepKind::Play,
            reason: reason.into(),
            playlist: Some(pl.clone()),
            item,
            time: t,
            title: self.st.title,
            object: self.st.obj,
            item_only: self.st.item_only,
            ..Step::default()
        };
        if let Some(it) = pl.items.get(item) {
            self.select_streams(it);
            match it.still_mode {
                1 => st.still_sec = f64::from(it.still_time),
                2 => st.still_sec = -1.0,
                _ => {}
            }
            if !it.ig.is_empty() {
                let k = (self.st.regs.psr[PSR_IG_STREAM] as usize).wrapping_sub(1);
                if let Some(s) = it.ig.get(k) {
                    st.menu = true;
                    st.ig_pid = s.pid;
                    if s.entry_type != 1 {
                        st.ig_clip = pl.sub_clip(s).to_string();
                    }
                }
            }
        }
        st
    }
}

/// How a run of commands ended, for the log.
fn what_ran(r: &RunResult) -> String {
    match r.kind {
        ResultKind::JumpObject | ResultKind::CallObject => format!("{:?} {}", r.kind, r.object),
        ResultKind::JumpTitle | ResultKind::CallTitle => format!("{:?} {}", r.kind, r.title),
        ResultKind::Play => format!("Play {:05}, item {}, mark {}", r.playlist, r.item, r.mark),
        ResultKind::LinkItem => format!("LinkItem {}", r.item),
        ResultKind::LinkMark => format!("LinkMark {}", r.mark),
        ResultKind::Error => format!("Error: {}", r.err.as_deref().unwrap_or_default()),
        k => format!("{k:?}"),
    }
}

fn mark_at(pl: &Playlist, mark: i64) -> Option<&crate::mpls::Mark> {
    let m = pl.marks.get(usize::try_from(mark).ok()?)?;
    (m.item < pl.items.len()).then_some(m)
}

/// Says whether a playlist must be presented one item at a time: random order, a still inside it,
/// or items whose streams differ (one continuous stream can only carry one set).
fn plays_item_by_item(pl: &Playlist) -> bool {
    if pl.playback_type >= 2 {
        return true;
    }
    for (i, it) in pl.items.iter().enumerate() {
        if it.still_mode != 0 {
            return true;
        }
        if i > 0 && !same_streams(&pl.items[0], it) {
            return true;
        }
    }
    false
}

fn same_streams(a: &PlayItem, b: &PlayItem) -> bool {
    if a.video.len() != b.video.len() || a.audio.len() != b.audio.len() {
        return false;
    }
    a.video.iter().zip(b.video.iter()).all(|(x, y)| x.pid == y.pid && x.coding == y.coding && x.format == y.format)
        && a.audio.iter().zip(b.audio.iter()).all(|(x, y)| x.pid == y.pid && x.coding == y.coding)
}

/// Numbers the entry mark at or before a place in the playlist.
fn chapter_at(pl: &Playlist, item: usize, t: u32) -> u32 {
    let (mut c, mut cur) = (0u32, 0xffffu32);
    for m in &pl.marks {
        if m.type_ != 1 {
            continue;
        }
        c += 1;
        if m.item < item || (m.item == item && m.time <= t) {
            cur = c;
        }
    }
    cur
}

fn pick_lang(streams: &[Stream], lang: u32) -> usize {
    streams.iter().position(|s| pack_lang(&s.lang) == lang).unwrap_or(0)
}
