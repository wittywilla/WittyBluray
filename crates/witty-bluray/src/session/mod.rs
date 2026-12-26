// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Blu-ray session of the `witty-disc-session` contract: it turns the navigator's steps into
//! what a player shows (the stream as byte ranges, the menu's buttons and their pictures, the
//! subtitles, the guide to the disc's playlists) and takes the player's keys back.
//!
//! WittyMediaPlayer links it in-process; a module serves it through `witty-disc-routes`. An encrypted
//! disc is refused when it is opened, before anything else is done with it. Nothing is decrypted.

mod bdj;
mod encrypted;
mod guide;
pub(crate) mod layout;
mod menu;
pub(crate) mod png;
pub(crate) mod second;
mod subs;
mod title;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use witty_disc_fs::DiscFs;
use witty_disc_session::log::{MENUS, NAV, note, quietly, word};
use witty_disc_session::{
    Action, Bdj, BoxError, CODE_PROTECTED, CODE_UNREADABLE, Info, Location, MSG_BLURAY_PROTECTED, MSG_DRIVE_UNREADABLE, Media, Opener,
    Prefs, Presentation, RefusalError, Session, Start, SubEvent, plain_reason, stop_presentation,
};

pub use bdj::{BDJ_HEIGHT, BDJ_IDLE, BDJ_WIDTH, JavaEvent, JavaHost, JavaLauncher, JavaSink};
#[cfg(test)]
pub(crate) use bdj::{asked_for, fault_in};
pub use encrypted::scrambled;
pub use guide::{Choice, Guide, MAX_OTHERS};

use crate::heuristics::{RankOptions, Ranking};
use crate::ig::Menu;
use crate::mpls::Playlist;
use crate::nav::{Nav, NavOptions, Step, StepKind};
use crate::open::{Disc, open_fs};
use crate::textst::TextCue;
use crate::vm::{NavTimer, RegisterOptions};

use layout::Laid;
use menu::{Art, MenuState};

/// Opens a disc for a session and refuses it if it is protected. `drive` says the disc is read
/// straight from a drive, where a disc the engine can't open at all counts as unreadable. No Java runs:
/// a disc with Java titles plays from its playlists.
pub fn open_session(fs: Box<dyn DiscFs>, drive: bool, prefs: Prefs) -> Result<BluraySession, BoxError> {
    open_session_with(fs, drive, prefs, None)
}

/// As [`open_session`], with a way to start Java for the disc's applications (used when
/// `Prefs::bdj` is on).
pub fn open_session_with(
    fs: Box<dyn DiscFs>,
    drive: bool,
    prefs: Prefs,
    java: Option<Arc<dyn JavaLauncher>>,
) -> Result<BluraySession, BoxError> {
    // The session looks at the disc's streams itself, before anything else is done with it.
    if scrambled(fs.as_ref()) {
        return Err(Box::new(RefusalError::new(CODE_PROTECTED, MSG_BLURAY_PROTECTED)));
    }
    let d = match open_fs(fs) {
        Ok(d) => d,
        Err(_) if drive => return Err(Box::new(RefusalError::new(CODE_UNREADABLE, MSG_DRIVE_UNREADABLE))),
        Err(e) => return Err(Box::new(e)),
    };
    if d.encrypted {
        let _ = d.close();
        return Err(Box::new(RefusalError::new(CODE_PROTECTED, MSG_BLURAY_PROTECTED)));
    }
    let disc = Arc::new(d);
    let nav = Nav::new(
        disc.clone(),
        NavOptions {
            registers: RegisterOptions {
                audio_lang: lang3(&prefs.audio_language),
                subtitle_lang: lang3(&prefs.subtitle_language),
                menu_lang: lang3(&prefs.menu_language),
                region: prefs.bluray_region,
                parental: prefs.bluray_age,
                country: prefs.country.to_uppercase(),
                ..RegisterOptions::default()
            },
        },
    );
    let mut core = Core::new(disc.clone(), nav, prefs);
    if core.prefs.angle > 0 {
        core.nav.set_angle(core.prefs.angle as u32);
    }
    if core.prefs.bdj && java.is_some() {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        core.bd.id = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        core.bd.link = Some(bdj::Link::new());
    }
    core.bd.launcher = java;
    let core = Arc::new(Mutex::new(core));
    core.lock().unwrap_or_else(|e| e.into_inner()).bd.me = Arc::downgrade(&core);
    Ok(BluraySession { core, disc })
}

/// Opens a disc as a boxed session, as `Opener` does.
pub fn open(fs: Box<dyn DiscFs>, drive: bool, prefs: Prefs) -> Result<Box<dyn Session>, BoxError> {
    Ok(Box::new(open_session(fs, drive, prefs)?))
}

/// The opener a module's routes and a player take: it runs for many sessions at once. No Java runs.
pub fn opener() -> Opener {
    Arc::new(open)
}

/// The opener of sessions that run a disc's Java applications through `java` when `Prefs::bdj` is on.
pub fn opener_with_java(java: Arc<dyn JavaLauncher>) -> Opener {
    Arc::new(move |fs, drive, prefs| Ok(Box::new(open_session_with(fs, drive, prefs, Some(java.clone()))?) as Box<dyn Session>))
}

/// A two-letter language as the disc's three letters: "" when it isn't a language known here.
pub(crate) fn lang3(code: &str) -> String {
    let code = code.trim().to_lowercase();
    if code.len() == 3 {
        return code;
    }
    let long = match code.as_str() {
        "en" => "eng",
        "fr" => "fra",
        "de" => "deu",
        "es" => "spa",
        "it" => "ita",
        "nl" => "nld",
        "pt" => "por",
        "ja" => "jpn",
        "zh" => "zho",
        "ko" => "kor",
        "ru" => "rus",
        "sv" => "swe",
        "da" => "dan",
        "no" => "nor",
        "fi" => "fin",
        "pl" => "pol",
        "cs" => "ces",
        "hu" => "hun",
        "el" => "ell",
        "tr" => "tur",
        "ar" => "ara",
        "he" => "heb",
        "th" => "tha",
        "ro" => "ron",
        "ca" => "cat",
        _ => "",
    };
    long.to_string()
}

fn same_playlist(a: &Option<Arc<Playlist>>, b: &Option<Arc<Playlist>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

/// One opened Blu-ray, as the session works it: what the Java applications' events also reach
/// through the lock of [`BluraySession`].
pub(crate) struct Core {
    prefs: Prefs,
    disc: Arc<Disc>,
    nav: Nav,

    current: Option<Presentation>,
    serial: i64,
    step: Option<Step>,
    /// What a title presentation plays.
    playlist: Option<Laid>,
    menu: Option<MenuState>,
    menus: HashMap<i64, Art>,
    art_seq: i64,
    menu_cache: HashMap<String, Option<Arc<Menu>>>,
    sub_pics: subs::SubPics,
    text_cues: HashMap<String, Vec<TextCue>>,
    /// Seconds into the playlist: continue here after a stream change.
    seek_to: f64,
    /// Where the next title begins, in seconds (`Start::From`).
    start_at: Option<f64>,
    timer: Option<NavTimer>,
    timer_at: Instant,
    /// The viewer's subtitle language is applied once, to the first title.
    subs_applied: bool,
    /// The engine's ranking of the disc and the guide made from it; both are worked out once.
    ranking: OnceLock<Arc<Ranking>>,
    guide: Option<Guide>,
    /// The playlist the viewer asked for by number or from the guide. It presents as a title, with its
    /// chapters and a place to seek to, even when no title of the disc's index names it.
    asked: Option<Arc<Playlist>>,
    /// The second picture showing, and where in the title it was turned on.
    second_video: Option<usize>,
    second_since: f64,
    /// Where the viewer was at their last action, in seconds.
    here: f64,
    /// The disc's Java applications.
    bd: bdj::BdjState,
}

impl Core {
    fn new(disc: Arc<Disc>, nav: Nav, prefs: Prefs) -> Self {
        Self {
            prefs,
            disc,
            nav,
            current: None,
            serial: 0,
            step: None,
            playlist: None,
            menu: None,
            menus: HashMap::new(),
            art_seq: 0,
            menu_cache: HashMap::new(),
            sub_pics: subs::SubPics::default(),
            text_cues: HashMap::new(),
            seek_to: 0.0,
            start_at: None,
            timer: None,
            timer_at: Instant::now(),
            subs_applied: false,
            ranking: OnceLock::new(),
            guide: None,
            asked: None,
            second_video: None,
            second_since: 0.0,
            here: 0.0,
            bd: bdj::BdjState::default(),
        }
    }

    /// What is showing, or a stop that says nothing has started.
    fn cur(&self) -> Presentation {
        self.current.clone().unwrap_or_else(|| stop_presentation(self.serial, "Nothing is playing yet."))
    }

    /// The playlist the ranking picked as the feature, or none.
    fn main_playlist(&self) -> Option<Arc<Playlist>> {
        let r = self.rank();
        r.main.and_then(|n| self.disc.playlist(n).cloned())
    }

    /// The engine's ranking of this disc, worked out once for the session. No second opinion from
    /// another reader is asked for.
    pub(crate) fn rank(&self) -> Arc<Ranking> {
        self.ranking.get_or_init(|| quietly(|| Arc::new(self.disc.analyze(&RankOptions::default())))).clone()
    }

    fn stop(&mut self, reason: &str) -> Presentation {
        self.serial += 1;
        let p = stop_presentation(self.serial, reason);
        self.current = Some(p.clone());
        self.menu = None;
        self.playlist = None;
        p
    }

    // ------------------------------------------------------------------ starting

    /// Begins the disc as its own program does. A disc whose program plays nothing (a copy of the
    /// film without one, or a first play that ends at once) starts with the playlist the engine
    /// picked as the film, rather than with an empty screen.
    fn start_disc(&mut self) -> Presentation {
        let st = self.nav.start();
        let p = self.show(st);
        if p.kind != "stop" || p.protected {
            return p;
        }
        let Some(main) = self.main_playlist() else { return p };
        let q = self.play(&main, 0, 0);
        if q.kind != "stop" {
            let mut q = q;
            q.reason = "This disc starts nothing by itself. Playing the main feature.".to_string();
            self.current = Some(q.clone());
            return q;
        }
        p
    }

    /// A Java top menu counts on what the disc's first play set up, and a session opened straight on a film never
    /// ran it: the menu is then reached the way the disc starts.
    fn menu_needs_first_play(&self) -> bool {
        let ix = &self.disc.index;
        self.bd.generation == 0
            && self.bd.launcher.is_some()
            && self.bd.start_error.is_none()
            && ix.top_menu.kind == crate::index::ObjectKind::Bdj
            && ix.first_play.kind != crate::index::ObjectKind::None
    }

    /// Plays a playlist (`ttn` is its number; 0 = the main feature) from a chapter (1-based; 0 = the
    /// start).
    fn play_title(&mut self, ttn: i64, chapter: i64) -> Presentation {
        let mut pl = i32::try_from(ttn).ok().and_then(|n| self.disc.playlist(n)).cloned();
        if pl.is_none() {
            pl = self.main_playlist();
        }
        let Some(pl) = pl else { return self.stop("The disc has nothing to play.") };
        let (mut item, mut t) = (0usize, 0u32);
        let chs = pl.chapters().unwrap_or_default();
        if chapter >= 1 && chapter as usize <= chs.len() {
            let c = &chs[chapter as usize - 1];
            (item, t) = (c.item, c.clip_time);
        }
        self.play(&pl, item, t)
    }

    /// Plays a playlist the viewer asked for, at a play item and a time in its clip.
    pub(crate) fn play(&mut self, pl: &Arc<Playlist>, item: usize, t: u32) -> Presentation {
        self.asked = Some(pl.clone());
        let st = self.nav.play_playlist(pl, item, t);
        self.show(st)
    }

    /// Plays one play item of a playlist from its start: an episode of a play-all playlist.
    fn play_item(&mut self, ttn: i64, item: i64) -> Presentation {
        let Some(pl) = i32::try_from(ttn).ok().and_then(|n| self.disc.playlist(n)).cloned() else {
            return self.stop("The disc has no such playlist.");
        };
        if pl.items.is_empty() {
            return self.stop("The disc has nothing to play.");
        }
        let item = usize::try_from(item).ok().filter(|i| *i < pl.items.len()).unwrap_or(0);
        let t = pl.items[item].in_;
        self.play(&pl, item, t)
    }

    // ------------------------------------------------------------------ timer

    /// Follows the navigator's timer: a disc's movie objects and buttons can both start or stop it.
    pub(crate) fn sync_timer(&mut self) {
        let t = self.nav.timer();
        if t == self.timer {
            return;
        }
        self.timer = t;
        if let Some(t) = t {
            self.timer_at = Instant::now() + Duration::from_secs(u64::from(t.seconds));
        }
    }

    fn tick_timer(&mut self) -> Option<Step> {
        self.sync_timer();
        if self.timer.is_none() || Instant::now() < self.timer_at {
            return None;
        }
        self.timer = None;
        Some(self.nav.nav_timer_fired())
    }

    /// Tells the disc's registers what is on show: its commands read the page and button to find out
    /// what was pressed.
    pub(crate) fn touch_menu_state(&mut self) {
        if let Some(ms) = &self.menu
            && let Some(p) = ms.page()
        {
            self.nav.set_menu_state(p.id as u32, ms.selected as u32);
        }
    }

    // ------------------------------------------------------------------ presenting

    pub(crate) fn show(&mut self, st: Step) -> Presentation {
        self.present(st, false)
    }

    /// Turns a step into a presentation; `rebuild` makes a new screen even for the same step (stream
    /// change, menu page change).
    pub(crate) fn present(&mut self, mut st: Step, rebuild: bool) -> Presentation {
        match st.kind {
            StepKind::Stay => return self.cur(),
            StepKind::Stop => {
                note(NAV, || format!("stopped: {}", st.reason));
                self.leave_bdj();
                let r = st.reason.clone();
                return self.stop(&r);
            }
            StepKind::Unsupported => {
                note(NAV, || format!("title {} is Java object {}", st.title, word(&st.bdj)));
                return self.present_bdj(&st, rebuild);
            }
            StepKind::Play => {}
        }
        self.leave_bdj();
        if st.playlist.is_none() {
            return self.stop("There is nothing to play here.");
        }
        if !rebuild {
            self.seek_to = 0.0;
            self.second_video = None;
        }
        // A playlist whose menu is always on is a menu. A playlist with a pop-up menu is a title that
        // carries the menu for the player's Menu key. Playlists that are not a numbered title (first-play
        // intros, menu transitions) present like menus without buttons: they play through.
        let mut popup: Option<Arc<Menu>> = None;
        if st.menu {
            match self.load_menu(&st) {
                None => st.menu = false,
                Some(m) if m.popup => {
                    st.menu = false;
                    popup = Some(m);
                }
                Some(_) => {}
            }
        }
        self.serial += 1;
        self.step = Some(st.clone());
        let mut p = Presentation { serial: self.serial, reason: st.reason.clone(), ..Presentation::default() };
        if !same_playlist(&st.playlist, &self.asked) {
            self.asked = None; // the disc has moved on to something of its own
        }
        let res = if st.menu || ((st.title == 0xffff || st.title == 0) && self.asked.is_none()) {
            if !rebuild {
                self.menu = None;
            }
            self.build_menu(&st, &mut p)
        } else {
            if !rebuild || popup.is_none() {
                self.menu = None;
            }
            let r = self.build_title(&st, &mut p);
            match (r, &popup) {
                (Ok(()), Some(m)) => {
                    let rate = self.video_rate(Some(&st));
                    self.menu_view(&mut p, m, true, rate);
                    Ok(())
                }
                (r, _) => r,
            }
        };
        if let Err(e) = res {
            let q = stop_presentation(self.serial, &plain_reason(&e));
            self.current = Some(q.clone());
            return q;
        }
        self.sync_timer();
        if self.timer.is_some() {
            let left = self.timer_at.saturating_duration_since(Instant::now()).as_secs_f64();
            if left > 0.0 {
                p.timer_sec = left;
            }
        }
        let p = self.bdj_over(p);
        self.current = Some(p.clone());
        p
    }

    /// Runs a Java title's applications when Java can run here. Otherwise plays what the title's own
    /// object says it plays, else the main feature.
    fn present_bdj(&mut self, st: &Step, rebuild: bool) -> Presentation {
        if let Some(p) = self.start_bdj_title(st) {
            return p;
        }
        let mut pl = None;
        if st.title >= 1
            && st.title != 0xffff
            && let Ok(o) = self.disc.bdj_object(&st.bdj)
            && let Some(n) = o.playlists.first()
        {
            pl = self.disc.playlist(*n).cloned();
        }
        if pl.is_none() {
            pl = self.main_playlist();
        }
        let Some(pl) = pl else {
            let r = st.reason.clone();
            return self.stop(&r);
        };
        let mut st2 = self.nav.play_playlist(&pl, 0, 0);
        st2.reason = if let (true, Some(e)) = (self.prefs.bdj, &self.bd.start_error) {
            format!("This disc's menu is a Java program, and Java could not start ({e}). Playing the main feature.")
        } else if self.prefs.bdj && self.bd.launcher.is_none() {
            "This disc's menu is a Java program, which this player doesn't run yet. Playing the main feature.".to_string()
        } else if !crate::bdj::here().on {
            crate::bdj::CANT_RUN.to_string()
        } else if self.prefs.bdj {
            "This disc's menu is a Java program that could not run. Playing the main feature.".to_string()
        } else {
            "This disc's menu is a Java program, and Java is off. Playing the main feature.".to_string()
        };
        self.present(st2, rebuild)
    }

    fn one_item(st: &Step) -> Option<usize> {
        st.item_only.then_some(st.item)
    }

    /// Reads (and caches) the step's menu graphics; `None` when there are none or they can't be read.
    fn load_menu(&mut self, st: &Step) -> Option<Arc<Menu>> {
        let pl = st.playlist.as_ref()?;
        if !st.menu || st.item >= pl.items.len() {
            return None;
        }
        let (mut clip, mut limit) = (st.ig_clip.clone(), 0u32);
        if clip.is_empty() {
            clip = pl.items[st.item].clip.clone();
            limit = 200000;
        }
        self.disc.clip(&clip)?;
        let key = format!("{clip}-{:x}", st.ig_pid);
        if let Some(m) = self.menu_cache.get(&key) {
            return m.clone();
        }
        let m = match self.disc.load_menu(&clip, st.ig_pid, limit) {
            Ok(m) if !m.pages.is_empty() && menu::drawable(&m) => Some(Arc::new(m)),
            _ => None,
        };
        note(MENUS, || match &m {
            Some(m) => {
                let buttons: usize = m.pages.iter().flat_map(|p| &p.bogs).map(|g| g.buttons.len()).sum();
                let kind = if m.popup { "pop-up menu" } else { "menu" };
                format!("{kind} read from clip {clip}: {} pages, {buttons} buttons, {} by {}", m.pages.len(), m.width, m.height)
            }
            None => format!("clip {clip} has menu graphics that can't be read or drawn"),
        });
        self.menu_cache.insert(key, m.clone());
        m
    }

    fn video_rate(&self, st: Option<&Step>) -> i32 {
        st.and_then(|st| st.playlist.as_ref().and_then(|pl| pl.items.get(st.item))).and_then(|it| it.video.first()).map_or(0, |v| v.rate)
    }

    // ------------------------------------------------------------------ actions

    /// What the disc forbids in this playlist and play item, named as the contract names locks.
    pub(crate) fn locks(&self, pl: &Playlist) -> Vec<String> {
        use crate::mpls::*;
        let mut out: Vec<String> = Vec::new();
        let mut add = |name: &str, uo: u64| {
            if self.nav.forbids(uo) {
                out.push(name.to_string());
            }
        };
        add("seek", UO_TIME_SEARCH);
        if !pl.random_access && out.last().is_none_or(|l| l != "seek") {
            out.push("seek".to_string());
        }
        let mut add = |name: &str, uo: u64| {
            if self.nav.forbids(uo) {
                out.push(name.to_string());
            }
        };
        add("chapter", UO_CHAPTER_SEARCH);
        add("skip", UO_SKIP_TO_NEXT);
        add("pause", UO_PAUSE_ON);
        add("audio", UO_PRIMARY_AUDIO);
        add("subtitle", UO_PG_CHANGE);
        add("angle", UO_ANGLE);
        add("secondaryAudio", UO_SEC_AUDIO_ON);
        add("secondaryAudioChange", UO_SEC_AUDIO);
        add("secondaryVideo", UO_SEC_VIDEO_ON);
        add("secondaryVideoChange", UO_SEC_VIDEO);
        out
    }

    /// The disc forbids an action now, unless the viewer turned the locks off: the current
    /// presentation again, with the reason.
    fn refused(&mut self, lock: &str, what: &str) -> Option<Presentation> {
        if self.prefs.ignore_locks {
            return None;
        }
        let cur = self.current.as_ref()?;
        if cur.kind != "title" || !cur.title.as_ref().is_some_and(|t| t.locks.iter().any(|l| l == lock)) {
            return None;
        }
        let mut p = cur.clone();
        p.reason = format!("This disc doesn't allow {what} here.");
        Some(p)
    }

    fn act(&mut self, a: Action) -> Presentation {
        if let Some(st) = self.tick_timer() {
            return self.show(st);
        }
        if let Some(p) = self.bdj_action(&a) {
            return p;
        }
        self.touch_menu_state();
        self.here = a.position_sec;
        if a.kind != "tick" {
            note(NAV, || format!("the player: {} {} at {:.1} s", word(&a.kind), word(&a.key), a.position_sec));
        }
        let cur = self.current.clone();
        match a.kind.as_str() {
            "tick" => self.cur(),
            "press" => {
                self.sync_position(a.position_sec); // pop-up menus read the chapter and time registers
                self.press(a.button)
            }
            "select" => {
                let p = self.select_button(a.button);
                self.touch_menu_state();
                p
            }
            "key" => {
                if matches!(a.key.as_str(), "next" | "prev")
                    && let Some(p) = self.refused("skip", "skipping")
                {
                    return p;
                }
                self.sync_position(a.position_sec);
                self.key_press(&a.key)
            }
            "ended" => {
                let st = self.nav.playlist_ended();
                self.show(st)
            }
            "title" => self.play_title(a.ttn, a.chapter),
            "menu" => {
                self.sync_position(a.position_sec);
                if self.menu_needs_first_play() {
                    return self.start_disc();
                }
                let st = self.nav.menu_call();
                self.show(st)
            }
            "resume" => {
                let st = self.nav.resume();
                self.show(st)
            }
            "chapter" => {
                if let Some(p) = self.refused("chapter", "changing chapter") {
                    return p;
                }
                self.key_press(if a.chapter > 0 { "next" } else { "prev" })
            }
            "audio" => {
                if let Some(p) = self.refused("audio", "changing the sound") {
                    return p;
                }
                self.nav.set_audio((a.stream + 1) as u32);
                if cur.as_ref().is_some_and(|c| c.kind == "title") && self.step.is_some() && self.playlist.is_some() {
                    self.seek_to = a.position_sec;
                    let st = self.step.clone().unwrap_or_default();
                    return self.present(st, true);
                }
                self.cur()
            }
            "angle" => {
                if let Some(p) = self.refused("angle", "changing the angle") {
                    return p;
                }
                self.nav.set_angle(a.stream as u32);
                if cur.as_ref().is_some_and(|c| c.kind == "title")
                    && let Some(st) = self.step.clone()
                {
                    self.seek_to = a.position_sec;
                    return self.present(st, true);
                }
                self.cur()
            }
            "subtitle" => {
                if let Some(p) = self.refused("subtitle", "changing the subtitles") {
                    return p;
                }
                let films = self.playlist.as_ref().and_then(|l| l.pl.items.get(self.step.as_ref()?.item)).map_or(0, |it| it.pg.len());
                if a.on && usize::try_from(a.stream).is_ok_and(|n| n >= films) && self.second_video.is_some() {
                    // Picture in picture's own, in place of the film's.
                    self.nav.set_pip_subtitle(Some((a.stream + 1) as u32));
                } else {
                    self.nav.set_pip_subtitle(None);
                    self.nav.set_subtitle((a.stream + 1) as u32, a.on);
                }
                if let Some(mut p) = cur.filter(|c| c.kind == "title" && c.title.is_some()) {
                    if let Some(tv) = p.title.as_mut() {
                        tv.sub_n = if a.on { a.stream } else { -1 };
                        tv.forced_stream = a.stream;
                    }
                    self.current = Some(p.clone());
                    return p;
                }
                self.cur()
            }
            "secondaryAudio" | "secondaryVideo" => self.choose_second(&a),
            _ => self.cur(),
        }
    }
}

impl Session for Core {
    fn info(&self) -> Info {
        let mut s = Self::info_of(&self.disc, &self.rank());
        if self.disc.bdj && self.bd.host.is_none() {
            if !self.prefs.bdj {
                s.notes.push("This disc's menus are Java programs, and Java is off. It plays the disc's titles instead.".to_string());
            } else if self.bd.launcher.is_none() {
                s.notes.push(
                    "This disc's menus are Java programs, which this player doesn't run yet. It plays the disc's titles instead."
                        .to_string(),
                );
            } else if let Some(e) = &self.bd.start_error {
                s.notes.push(format!(
                    "This disc's menus are Java programs, and Java could not start ({e}). It plays the disc's titles instead."
                ));
            }
        }
        s
    }

    fn start(&mut self, how: &Start) -> Presentation {
        match how {
            Start::Disc => self.start_disc(),
            // A Blu-ray has one menu program: the top menu.
            Start::Menu { .. } => {
                let st = self.nav.play_title(0);
                self.show(st)
            }
            Start::Title { ttn, chapter } => self.play_title(*ttn, *chapter),
            Start::From { ttn, chapter, sec } => {
                self.start_at = (*sec > 0.0).then_some(*sec);
                let p = self.play_title(*ttn, *chapter);
                self.start_at = None;
                p
            }
            Start::Item { ttn, item } => self.play_item(*ttn, *item),
        }
    }

    fn current(&self) -> Presentation {
        self.cur()
    }

    fn do_action(&mut self, a: Action) -> Presentation {
        self.act(a)
    }

    fn upcoming(&mut self) -> Option<Media> {
        self.next_menu_clip()
    }

    fn locate(&mut self, sec: f64) -> Result<Location, BoxError> {
        let Some(laid) = &self.playlist else { return Ok(Location { offset: 0, sec: 0.0, pts: -1 }) };
        Ok(self.locate_laid(laid, sec)?)
    }

    fn art(&mut self, art: i64, kind: &str, n: i64, f: i64, size: Option<(u32, u32)>) -> Option<Vec<u8>> {
        self.menu_art(art, kind, n, f, size)
    }

    fn sound(&mut self, id: i64) -> Option<Vec<u8>> {
        self.disc.sounds()?.wav(id)
    }

    fn subtitles(&mut self, ttn: i64, n: i64, from: f64, to: f64) -> Result<Vec<SubEvent>, BoxError> {
        Ok(self.subtitle_events(ttn, n, from, to)?)
    }

    fn sub_pic(&mut self, key: &str) -> Option<Vec<u8>> {
        self.sub_pics.get(key).filter(|p| !p.is_empty()).map(<[u8]>::to_vec)
    }

    fn bdj(&self) -> Option<Arc<dyn Bdj>> {
        self.bd.link.clone().map(|l| l as Arc<dyn Bdj>)
    }

    fn close(&mut self) -> Result<(), BoxError> {
        self.close_bdj();
        self.disc.close()?;
        Ok(())
    }
}

impl Core {
    fn info_of(disc: &Disc, rank: &Ranking) -> Info {
        let main = rank.main.filter(|m| *m >= 0);
        Info {
            kind: "bluray".to_string(),
            label: disc.label.clone(),
            main: main.map_or(0, i64::from),
            titles: crate::titles::titles(disc, rank),
            has_menus: !(disc.recording || disc.movie_only),
            stereo_3d: disc.stereo3d,
            ..Info::default()
        }
    }
}

#[cfg(test)]
impl Core {
    /// Makes a presentation the one showing, for tests of the menu's keys.
    pub(crate) fn current_for_test(&mut self, p: Presentation) {
        self.current = Some(p);
    }

    /// Sets whether the running title's object masks the menu call.
    pub(crate) fn mask_menu_call_for_test(&mut self, on: bool) {
        self.bd.obj.as_mut().expect("the title's object").menu_call_mask = on;
    }
}

/// One opened Blu-ray. The disc's Java applications act on it from a thread of their own, so the
/// session's state sits behind a lock that its methods and that thread take in turn.
pub struct BluraySession {
    core: Arc<Mutex<Core>>,
    disc: Arc<Disc>,
}

impl BluraySession {
    fn lock(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs something on the session's state, and shows a player what it did.
    fn with<R>(&self, f: impl FnOnce(&mut Core) -> R) -> R {
        let mut c = self.lock();
        if let Some(l) = &c.bd.link {
            l.touch();
        }
        let r = f(&mut c);
        c.publish();
        r
    }

    /// The disc, for callers that want to look at it.
    pub fn disc(&self) -> &Arc<Disc> {
        &self.disc
    }

    /// The engine's ranking of the disc in a form for a window. It is built once.
    pub fn guide(&mut self) -> Guide {
        self.with(|c| c.guide())
    }

    /// Plays one of the guide's choices.
    pub fn choose(&mut self, id: &str) -> Result<Presentation, RefusalError> {
        self.with(|c| c.choose(id))
    }

    /// The clips of a sub-path as a stream of their own, for a stream kept outside the main path
    /// (browsable slideshow music, for one), and whether it plays again when it ends.
    pub fn sub_path_media(&self, pl: &crate::mpls::Playlist, st: &crate::mpls::Stream) -> crate::Result<(witty_disc_session::Media, bool)> {
        self.lock().sub_path_media(pl, st)
    }

    /// What Java and its applications printed lately, and what the session said about them.
    pub fn java_log(&self) -> Vec<String> {
        self.lock().bd.link.as_ref().map(|l| l.log()).unwrap_or_default()
    }
}

impl Drop for BluraySession {
    fn drop(&mut self) {
        self.lock().close_bdj();
    }
}

impl Session for BluraySession {
    fn info(&self) -> Info {
        self.lock().info()
    }
    fn start(&mut self, how: &Start) -> Presentation {
        self.with(|c| c.start(how))
    }
    fn current(&self) -> Presentation {
        self.lock().current()
    }
    fn do_action(&mut self, a: Action) -> Presentation {
        self.with(|c| c.do_action(a))
    }
    // Not `with`: nothing changes, and looking ahead isn't somebody watching.
    fn upcoming(&mut self) -> Option<Media> {
        self.lock().upcoming()
    }
    fn locate(&mut self, sec: f64) -> Result<Location, BoxError> {
        self.lock().locate(sec)
    }
    fn art(&mut self, art: i64, kind: &str, n: i64, f: i64, size: Option<(u32, u32)>) -> Option<Vec<u8>> {
        self.lock().art(art, kind, n, f, size)
    }
    fn sound(&mut self, id: i64) -> Option<Vec<u8>> {
        self.lock().sound(id)
    }
    fn subtitles(&mut self, ttn: i64, n: i64, from: f64, to: f64) -> Result<Vec<SubEvent>, BoxError> {
        self.lock().subtitles(ttn, n, from, to)
    }
    fn sub_pic(&mut self, key: &str) -> Option<Vec<u8>> {
        self.lock().sub_pic(key)
    }
    fn bdj(&self) -> Option<Arc<dyn Bdj>> {
        self.lock().bdj()
    }
    fn close(&mut self) -> Result<(), BoxError> {
        self.lock().close()
    }
}

#[cfg(test)]
impl BluraySession {
    /// Shortens how long Java may go unasked, so a test needn't wait 3 minutes.
    pub(crate) fn set_bdj_idle(&self, d: Duration) {
        if let Some(l) = &self.lock().bd.link {
            l.set_idle_after(d);
        }
    }
}

/// The navigator behind the session's lock, for tests that look at what the disc's own program does.
#[cfg(test)]
pub(crate) struct NavGuard<'a>(MutexGuard<'a, Core>);

#[cfg(test)]
impl std::ops::Deref for NavGuard<'_> {
    type Target = Nav;
    fn deref(&self) -> &Nav {
        &self.0.nav
    }
}

#[cfg(test)]
impl std::ops::DerefMut for NavGuard<'_> {
    fn deref_mut(&mut self) -> &mut Nav {
        &mut self.0.nav
    }
}

#[cfg(test)]
impl BluraySession {
    /// The session's state, for tests that reach into it.
    pub(crate) fn core(&self) -> MutexGuard<'_, Core> {
        self.lock()
    }

    pub(crate) fn nav_mut(&self) -> NavGuard<'_> {
        NavGuard(self.lock())
    }

    /// Makes a presentation the one showing, for tests of the menu's keys.
    pub(crate) fn current_for_test(&mut self, p: Presentation) {
        self.lock().current_for_test(p);
    }

    /// Gives the session running applications of a host of the test's own.
    pub(crate) fn attach_java(&mut self, host: Arc<dyn JavaHost>) {
        let mut c = self.lock();
        if c.bd.link.is_none() {
            c.bd.link = Some(bdj::Link::new());
        }
        c.bd.host = Some(host.clone());
        if let Some(l) = &c.bd.link {
            l.set_host(Some(host));
        }
    }

    /// Says the applications are on screen (or not): their graphics plane goes over the current
    /// presentation, and the viewer's keys go to them.
    pub(crate) fn java_on_screen(&mut self, on: bool) {
        self.lock().java_on_screen(on);
    }

    /// Carries out what an application asked for.
    pub(crate) fn java_event(&mut self, e: &JavaEvent) {
        self.with(|c| c.bdj_event(e));
    }
}
