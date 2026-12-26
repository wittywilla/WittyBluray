// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's Java applications (BD-J) as the session sees them: they run in a Java process that a
//! [`JavaLauncher`] starts, draw into a picture the player lays over the video, and ask for
//! playlists, which play here like any other. The navigator's registers are the truth; the
//! applications keep a copy.
//!
//! The session assumes nothing about where the process runs. [`JavaHost`] is one running set of
//! applications for one disc (lines in, a picture out) and [`JavaSink`] is what hears them; the
//! engine's own [`crate::bdj::LocalJava`] starts Java as a child of this process, and
//! [`crate::bdj::RemoteJava`] reaches it in another process over a link. The limits on the process belong to whoever starts it.
//!
//! With no Java, a disc with BD-J titles plays from its playlists (see `present_bdj`) and
//! `Info::notes` says so.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use witty_disc_session::log::{BDJ, note_apart, word};
use witty_disc_session::{Action, Bdj, BdjPoll, BdjView, Media, Menu, Presentation};

use super::Core;
use crate::bdjo::BDJObject;
use crate::mpls::{UO_MENU_CALL, UO_SKIP_TO_NEXT};
use crate::open::Disc;
use crate::vm::{PSR_ANGLE, PSR_AUDIO, PSR_SECONDARY, Registers};

/// Size of the applications' graphics plane.
pub const BDJ_WIDTH: i64 = 1920;
/// Size of the applications' graphics plane.
pub const BDJ_HEIGHT: i64 = 1080;

/// Something an application asked for: play, stop, pause, resume, seek, rate, video, sound, psr, gpr,
/// title, appstarted, appfailed, appdestroyed, limit, exit.
pub type JavaEvent = crate::bdj::Event;

/// One disc's running Java applications, wherever they run.
pub trait JavaHost: Send + Sync {
    /// Gives the applications the player's registers, so they start from its state.
    fn sync(&self, r: &Registers);
    /// Ends what is running and starts a title's applications.
    fn start_title(&self, title: i64, o: &BDJObject);
    /// Sends the applications one line (`key 38`, `pointer 960 540`, `time 12.500`, `ended`, ...).
    fn send(&self, line: &str);
    /// The applications' graphics now, as PNG, with the picture's number.
    fn png(&self) -> (Vec<u8>, i64);
    /// The newest picture's number.
    fn version(&self) -> i64;
    /// Ends the process and its files.
    fn close(&self);
}

/// What hears one set of applications, from whatever thread the host calls it on. Nothing here may
/// call back into the host's `close`.
pub trait JavaSink: Send + Sync {
    /// The applications asked for something (the last event of a process is `exit`).
    fn event(&self, e: JavaEvent);
    /// A new picture is there.
    fn frame(&self, version: i64);
    /// A line the process printed.
    fn log(&self, line: &str);
    /// The process ended; `stopped` means the session asked it to go.
    fn exit(&self, error: Option<String>, stopped: bool);
}

/// Starts Java for a disc.
pub trait JavaLauncher: Send + Sync {
    /// Starts the disc's applications' process. `session` names this session's working folder.
    /// An error says why Java could not run, and the disc plays from its playlists instead.
    fn start(&self, disc: &Arc<Disc>, session: &str, sink: Arc<dyn JavaSink>) -> Result<Arc<dyn JavaHost>, String>;
}

/// How long a session with Java running may go unasked. A player showing the applications asks every 8 seconds at
/// most (`bdj_wait`), so this means the viewer has gone, and a Java process is too much to leave running. With how
/// often it is looked at, Java is gone 30 seconds after the last question.
pub const BDJ_IDLE: Duration = Duration::from_secs(25);
/// How often a disc's requests may start something expensive.
const BDJ_PACE: Duration = Duration::from_millis(150);
/// A menu that ends itself more than this often within the window plays the feature instead.
const BDJ_MENU_EXITS: usize = 3;
const BDJ_MENU_EXIT_WINDOW: Duration = Duration::from_secs(60);
/// What a session remembers of what Java printed.
const LOG_KEPT: usize = 200;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct LinkState {
    changes: i64,
    presentation: Option<Presentation>,
    sent: Option<Presentation>,
    sounds: Vec<i64>,
    pause: Option<bool>,
    seek: Option<f64>,
    active: bool,
    host: Option<Arc<dyn JavaHost>>,
    frame_seen: i64,
    log: Vec<String>,
}

/// What a player waits on: the applications' changes and graphics. It is shared by the session, the
/// thread that follows the applications and the player's polls.
pub(crate) struct Link {
    st: Mutex<LinkState>,
    cv: Condvar,
    tx: Mutex<Option<SyncSender<JavaEvent>>>,
    pending: [AtomicI32; 2],
    asked: Mutex<Instant>,
    /// How long it may go unasked before its process is ended: [`BDJ_IDLE`], shorter in tests.
    idle_after: Mutex<Duration>,
}

fn pending_slot(kind: &str) -> Option<usize> {
    match kind {
        "play" => Some(0),
        "title" => Some(1),
        _ => None,
    }
}

impl Link {
    pub(crate) fn new() -> Arc<Link> {
        Arc::new(Link {
            st: Mutex::new(LinkState::default()),
            cv: Condvar::new(),
            tx: Mutex::new(None),
            pending: [AtomicI32::new(0), AtomicI32::new(0)],
            asked: Mutex::new(Instant::now()),
            idle_after: Mutex::new(BDJ_IDLE),
        })
    }

    /// Notes that someone asked: the session is in use.
    pub(crate) fn touch(&self) {
        *lock(&self.asked) = Instant::now();
    }

    fn idle(&self) -> Duration {
        lock(&self.asked).elapsed()
    }

    /// Whether nobody has asked for longer than the session may go unasked.
    fn unwatched(&self) -> bool {
        self.idle() > *lock(&self.idle_after)
    }

    /// How often the follower looks: every 5 s, or sooner when the idle limit is shorter.
    fn look_every(&self) -> Duration {
        (*lock(&self.idle_after) / 4).clamp(Duration::from_millis(20), Duration::from_secs(5))
    }

    /// Sets how long the session may go unasked (tests use a short one).
    #[cfg(test)]
    pub(crate) fn set_idle_after(&self, d: Duration) {
        *lock(&self.idle_after) = d;
    }

    /// Wakes whoever polls: something changed.
    pub(crate) fn kick(&self) {
        lock(&self.st).changes += 1;
        self.cv.notify_all();
    }

    pub(crate) fn host(&self) -> Option<Arc<dyn JavaHost>> {
        lock(&self.st).host.clone()
    }

    pub(crate) fn set_host(&self, h: Option<Arc<dyn JavaHost>>) {
        let mut s = lock(&self.st);
        s.host = h;
        s.frame_seen = 0;
        s.changes += 1;
        drop(s);
        self.cv.notify_all();
    }

    pub(crate) fn set_active(&self, on: bool) {
        lock(&self.st).active = on;
    }

    /// Shows the player what the session shows now; a change is a reason to poll again.
    pub(crate) fn publish(&self, p: Option<&Presentation>) {
        let mut s = lock(&self.st);
        if s.presentation.as_ref() != p {
            s.presentation = p.cloned();
            s.changes += 1;
            drop(s);
            self.cv.notify_all();
        }
    }

    pub(crate) fn push_sound(&self, id: i64) {
        let mut s = lock(&self.st);
        if s.sounds.len() < 16 {
            s.sounds.push(id);
            s.changes += 1;
            drop(s);
            self.cv.notify_all();
        }
    }

    pub(crate) fn set_pause(&self, v: bool) {
        let mut s = lock(&self.st);
        s.pause = Some(v);
        s.changes += 1;
        drop(s);
        self.cv.notify_all();
    }

    pub(crate) fn set_seek(&self, v: f64) {
        let mut s = lock(&self.st);
        s.seek = Some(v);
        s.changes += 1;
        drop(s);
        self.cv.notify_all();
    }

    pub(crate) fn note(&self, line: &str) {
        let mut s = lock(&self.st);
        if s.log.len() >= LOG_KEPT {
            s.log.remove(0);
        }
        s.log.push(line.chars().take(2048).collect());
    }

    pub(crate) fn log(&self) -> Vec<String> {
        lock(&self.st).log.clone()
    }

    fn set_tx(&self, tx: Option<SyncSender<JavaEvent>>) {
        *lock(&self.tx) = tx;
        for p in &self.pending {
            p.store(0, Ordering::SeqCst);
        }
    }
}

/// What a program asked the player for: its numbers only, for its words may be anybody's.
pub(crate) fn asked_for(e: &JavaEvent) -> String {
    let numbers: Vec<&str> = e.args.iter().map(String::as_str).filter(|a| a.len() < 24 && a.parse::<f64>().is_ok()).take(8).collect();
    format!("the Java program asks: {} {}", word(&e.kind), numbers.join(" ")).trim_end().to_string()
}

/// The fault a printed line tells of: the exception's class, or a line of its stack. What else a program prints (a
/// film's name, a path, words for the viewer) isn't for the log: `None`.
pub(crate) fn fault_in(line: &str) -> Option<String> {
    let name = |s: &str| !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._$<>".contains(c));
    let l = line.trim();
    if let Some(place) = l.strip_prefix("at ") {
        let (place, _) = place.split_once('(')?;
        return name(place).then(|| format!("at {place}"));
    }
    l.split([' ', ':', '"']).find(|w| name(w) && w.contains('.') && (w.ends_with("Exception") || w.ends_with("Error"))).map(Into::into)
}

impl JavaSink for Link {
    fn event(&self, e: JavaEvent) {
        let Some(tx) = lock(&self.tx).clone() else { return };
        if e.kind == "exit" {
            let _ = tx.send(e); // never lost: the loop is waiting for it to end
            return;
        }
        let slot = pending_slot(&e.kind);
        if let Some(i) = slot {
            self.pending[i].fetch_add(1, Ordering::SeqCst);
        }
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = tx.try_send(e) {
            // a disc flooding the link loses its own messages
            if let Some(i) = slot {
                self.pending[i].fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    fn frame(&self, _version: i64) {
        self.kick();
    }

    fn log(&self, line: &str) {
        if let Some(f) = fault_in(line) {
            note_apart(BDJ, || format!("the Java program: {f}"));
        }
        self.note(line);
    }

    fn exit(&self, error: Option<String>, stopped: bool) {
        let how = if stopped { "was ended" } else { "ended by itself" };
        note_apart(BDJ, || format!("the Java process {how}{}", if error.is_some() { ", with an error" } else { "" }));
        if let Some(e) = error
            && !stopped
        {
            self.note(&format!("the Java process ended: {e}"));
        }
    }
}

impl Bdj for Link {
    fn poll(&self, since: i64, wait: Duration) -> BdjPoll {
        self.touch();
        let end = Instant::now() + wait;
        let mut s = lock(&self.st);
        while s.changes == since && s.host.is_some() {
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            s = self.cv.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        self.touch();
        let mut out = BdjPoll { change: s.changes, ..BdjPoll::default() };
        let Some(host) = s.host.clone() else {
            out.gone = true;
            out.presentation = s.presentation.clone();
            return out;
        };
        if s.presentation != s.sent {
            out.presentation = s.presentation.clone();
            s.sent = s.presentation.clone();
        }
        out.sounds = std::mem::take(&mut s.sounds);
        out.pause = s.pause.take();
        out.seek = s.seek.take();
        if s.active {
            let v = host.version();
            if v != s.frame_seen {
                s.frame_seen = v;
                out.frame = true;
            }
        }
        out
    }

    fn frame(&self) -> Option<Vec<u8>> {
        self.touch();
        let host = self.host()?;
        let (b, _) = host.png();
        Some(b)
    }
}

/// A session's Java side.
#[derive(Default)]
pub(crate) struct BdjState {
    /// Starts Java for this session, when there is a way to.
    pub launcher: Option<Arc<dyn JavaLauncher>>,
    /// Names this session's working folder.
    pub id: String,
    /// What a player polls and the applications' threads share.
    pub link: Option<Arc<Link>>,
    /// The running applications' process.
    pub host: Option<Arc<dyn JavaHost>>,
    /// Counts the processes this session has started, so a late event of an old one is ignored.
    pub generation: u64,
    /// The session itself, for the thread that follows the applications.
    pub me: Weak<Mutex<Core>>,
    /// Why Java would not start, when it did not.
    pub start_error: Option<String>,
    /// The title's object.
    pub obj: Option<BDJObject>,
    pub failed: usize,
    /// The current presentation belongs to the applications.
    pub active: bool,
    /// The applications listen for a pointer, so taps on the picture reach them.
    pub pointer: bool,
    /// Where the applications put the video on a 1920 by 1080 frame.
    pub video: Vec<i64>,
    /// Why the process was ended, if it passed a limit or nobody was asking.
    pub limit: String,
    /// How many of the title's applications have ended themselves, and when the disc last went
    /// back to its menu because of that.
    pub ended: usize,
    pub menu_exits: Vec<Instant>,
    /// When the last request that starts something expensive was carried out.
    pub last_go: Option<Instant>,
}

fn arg_int(a: &[String], i: usize) -> i64 {
    a.get(i).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(-1)
}

fn arg_float(a: &[String], i: usize) -> f64 {
    a.get(i).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// The registers a disc's own commands may not change stay out of the applications' reach too.
fn player_setting(n: usize) -> bool {
    n == 13 || (15..=21).contains(&n) || (23..=31).contains(&n) || (48..=61).contains(&n) || n >= 96
}

fn or_dash(s: String) -> String {
    if s.is_empty() { "-".to_string() } else { s }
}

impl Core {
    fn warn(&self, what: &str) {
        if let Some(l) = &self.bd.link {
            l.note(what);
        }
    }

    /// Shows the player what is showing now.
    pub(crate) fn publish(&self) {
        if let Some(l) = &self.bd.link {
            l.publish(self.current.as_ref());
        }
    }

    fn kick(&self) {
        if let Some(l) = &self.bd.link {
            l.kick();
        }
    }

    /// Starts Java for this session, once. `None` means BD-J is off or cannot run, and the disc plays
    /// from its playlists instead.
    fn ensure_host(&mut self) -> Option<Arc<dyn JavaHost>> {
        if let Some(h) = &self.bd.host {
            return Some(h.clone());
        }
        if !self.prefs.bdj {
            return None;
        }
        let launcher = self.bd.launcher.clone()?;
        let link = self.bd.link.clone()?;
        let (tx, rx) = sync_channel::<JavaEvent>(4096);
        link.set_tx(Some(tx));
        let sink: Arc<dyn JavaSink> = link.clone();
        match launcher.start(&self.disc, &self.bd.id, sink) {
            Ok(h) => {
                self.bd.start_error = None;
                self.bd.generation += 1;
                self.bd.host = Some(h.clone());
                self.bd.limit.clear();
                link.set_host(Some(h.clone()));
                let (me, generation) = (self.bd.me.clone(), self.bd.generation);
                std::thread::spawn(move || event_loop(me, link, rx, generation));
                Some(h)
            }
            Err(e) => {
                link.set_tx(None);
                self.warn(&format!("BD-J could not start: {e}"));
                self.bd.start_error = Some(e);
                None
            }
        }
    }

    /// Carries out what an application asked for. Everything here came from disc code, so numbers are
    /// checked like any other disc data.
    pub(crate) fn bdj_event(&mut self, e: &JavaEvent) {
        let a = &e.args;
        note_apart(BDJ, || asked_for(e));
        match e.kind.as_str() {
            "play" => self.bdj_play(arg_int(a, 0), arg_int(a, 1), arg_int(a, 2), arg_float(a, 3)),
            "stop" => {
                self.current = Some(self.bdj_view(None));
                self.kick();
            }
            "pause" | "resume" => {
                if let Some(l) = &self.bd.link {
                    l.set_pause(e.kind == "pause");
                }
            }
            "seek" => {
                if let Some(l) = &self.bd.link {
                    l.set_seek(arg_float(a, 0));
                }
            }
            "video" if a.len() == 4 => {
                let (x, y, w, h) = (arg_int(a, 0), arg_int(a, 1), arg_int(a, 2), arg_int(a, 3));
                if x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= BDJ_WIDTH && y + h <= BDJ_HEIGHT {
                    self.bd.video = vec![x, y, w, h];
                    if let Some(v) = self.current.as_mut().and_then(|p| p.bdj.as_mut()) {
                        v.video = vec![x, y, w, h];
                    }
                    self.kick();
                }
            }
            "pointer" => {
                // Whether the applications listen for a pointer: only then does a tap reach them.
                let on = arg_int(a, 0) == 1;
                if on != self.bd.pointer {
                    self.bd.pointer = on;
                    if let Some(v) = self.current.as_mut().and_then(|p| p.bdj.as_mut()) {
                        v.pointer = on;
                    }
                    self.kick();
                }
            }
            "sound" => {
                let id = arg_int(a, 0);
                if id >= 0
                    && let Some(l) = &self.bd.link
                {
                    l.push_sound(id);
                }
            }
            "gpr" => {
                let n = arg_int(a, 0);
                let regs = self.nav.registers_mut();
                if n >= 0
                    && (n as usize) < regs.gpr.len()
                    && let Some(Ok(v)) = a.get(1).map(|v| v.parse::<u32>())
                {
                    regs.gpr[n as usize] = v;
                }
            }
            "psr" => {
                let n = arg_int(a, 0);
                if (0..128).contains(&n)
                    && !player_setting(n as usize)
                    && let Some(Ok(v)) = a.get(1).map(|v| v.parse::<u32>())
                {
                    let n = n as usize;
                    let regs = self.nav.registers_mut();
                    let changed = regs.psr[n] != v;
                    regs.psr[n] = v;
                    if changed
                        && matches!(n, PSR_AUDIO | PSR_ANGLE | PSR_SECONDARY)
                        && self.current.as_ref().is_some_and(|c| c.kind == "title")
                        && let Some(st) = self.step.clone()
                    {
                        self.present(st, true);
                        self.kick();
                    }
                }
            }
            "title" => {
                let st = self.nav.play_title(arg_int(a, 0));
                self.show(st);
                self.kick();
            }
            "appfailed" => {
                self.bd.failed += 1;
                self.warn("a BD-J application failed");
                // A title whose applications will not run is what happens without Java, so it ends
                // the same way: the disc plays from its playlists.
                let n = self.bd.obj.as_ref().map(|o| o.autostart().len());
                let drawn = self.bd.host.as_ref().is_some_and(|h| h.version() == 0);
                if n.is_some_and(|n| self.bd.failed >= n) && drawn {
                    self.bdj_fallback("This disc's menu could not run. Playing the main feature.");
                }
            }
            "appdestroyed" => {
                self.bd.ended += 1;
                let n = self.bd.obj.as_ref().map(|o| o.autostart().len());
                if self.bd.active && n.is_some_and(|n| self.bd.ended >= n) {
                    self.bdj_apps_ended();
                }
            }
            "limit" => {
                self.bd.limit = a.join(" ");
                self.warn(&format!("BD-J application stopped: {}", self.bd.limit));
            }
            "exit" => {
                self.bd.active = false;
                self.bd.host = None;
                if let Some(l) = &self.bd.link {
                    l.set_active(false);
                    l.set_host(None);
                }
                if self.current.as_ref().is_some_and(|p| p.bdj.is_some()) {
                    let why = if self.bd.limit.is_empty() {
                        "This disc's menu stopped unexpectedly. Playing the main feature.".to_string()
                    } else {
                        format!("This disc's menu was stopped because {}. Playing the main feature.", self.bd.limit)
                    };
                    self.warn("BD-J stopped while it was on screen: playing the main feature");
                    self.bdj_fallback_step(&why);
                }
                self.kick();
            }
            _ => {}
        }
    }

    /// A title whose applications have all finished by themselves. A film they started goes on; with
    /// nothing playing the disc goes back to its menu. A menu that ends itself each time it starts
    /// would loop for ever, so after a few goes the disc plays its feature instead.
    fn bdj_apps_ended(&mut self) {
        self.bd.active = false;
        if let Some(l) = &self.bd.link {
            l.set_active(false);
        }
        if let Some(p) = self.current.as_mut()
            && p.kind == "title"
        {
            p.bdj = None;
            self.serial += 1;
            p.serial = self.serial;
            self.kick();
            return;
        }
        let now = Instant::now();
        self.bd.menu_exits.retain(|t| now.duration_since(*t) < BDJ_MENU_EXIT_WINDOW);
        self.bd.menu_exits.push(now);
        if self.bd.menu_exits.len() > BDJ_MENU_EXITS {
            self.bdj_fallback("This disc's menu keeps closing. Playing the main feature.");
            return;
        }
        let st = self.nav.menu_call();
        self.show(st);
        self.kick();
    }

    /// Ends the applications and plays the feature.
    fn bdj_fallback(&mut self, why: &str) {
        self.warn(&format!("BD-J gave up: playing the main feature ({why})"));
        if let Some(h) = &self.bd.host {
            h.send("stopapps");
        }
        self.bd.active = false;
        if let Some(l) = &self.bd.link {
            l.set_active(false);
        }
        self.bdj_fallback_step(why);
        self.kick();
    }

    fn bdj_fallback_step(&mut self, why: &str) {
        let Some(pl) = self.main_playlist() else {
            self.stop(why);
            return;
        };
        let mut st = self.nav.play_playlist(&pl, 0, 0);
        st.reason = why.to_string();
        self.present(st, false);
    }

    /// The presentation of the applications' graphics over whatever plays.
    fn bdj_view(&mut self, media: Option<Media>) -> Presentation {
        self.serial += 1;
        let media = media.unwrap_or_else(|| Media { kind: "none".to_string(), ..Media::default() });
        let p = Presentation {
            kind: "menu".to_string(),
            serial: self.serial,
            media: Some(media),
            menu: Some(Menu { width: BDJ_WIDTH, height: BDJ_HEIGHT, aspect: "16:9".to_string(), buttons: Vec::new(), ..Menu::default() }),
            ..Presentation::default()
        };
        self.bdj_over(p)
    }

    /// Marks a presentation as having the applications' graphics plane over it.
    pub(crate) fn bdj_over(&self, mut p: Presentation) -> Presentation {
        if self.bd.active {
            let clip = p.kind == "menu" && p.media.as_ref().is_some_and(|m| m.kind == "clip");
            let skip = if clip { self.skip_key().to_string() } else { String::new() };
            p.bdj = Some(BdjView { video: self.bd.video.clone(), pointer: self.bd.pointer, skip });
        }
        p
    }

    /// The key that asks the applications to pass the clip playing, where the disc's rules allow one.
    fn skip_key(&self) -> &'static str {
        if !self.nav.forbids(UO_SKIP_TO_NEXT) {
            "next"
        } else if !self.nav.forbids(UO_MENU_CALL) && !self.bd.obj.as_ref().is_some_and(|o| o.menu_call_mask) {
            "menu"
        } else {
            ""
        }
    }

    /// Starts a BD-J object's applications; `None` when they cannot run here, and the caller falls back.
    pub(crate) fn start_bdj_title(&mut self, st: &crate::nav::Step) -> Option<Presentation> {
        let host = self.ensure_host()?;
        let obj = match self.disc.bdj_object(&st.bdj) {
            Ok(o) => o,
            Err(e) => {
                self.warn(&format!("a BD-J title can't be read: {e}"));
                return None;
            }
        };
        if obj.autostart().is_empty() {
            return None;
        }
        self.bd.failed = 0;
        self.bd.ended = 0;
        self.bd.active = true;
        self.bd.video.clear();
        if let Some(l) = &self.bd.link {
            l.set_active(true);
        }
        host.sync(self.nav.registers());
        host.start_title(st.title, &obj);
        let first = (obj.autostart_first && !obj.playlists.is_empty()).then(|| obj.playlists[0]);
        self.bd.obj = Some(obj);
        self.menu = None;
        self.playlist = None;
        self.current = Some(self.bdj_view(None));
        if let Some(n) = first {
            self.bdj_play(i64::from(n), -1, -1, 0.0);
        }
        self.current.clone()
    }

    /// Plays what an application asked for. Long playlists present as a title, with chapters and
    /// subtitles; short ones (a menu's moving background) present as a clip with nothing to press but
    /// the application's own graphics.
    fn bdj_play(&mut self, n: i64, item: i64, mark: i64, at: f64) {
        let Some(host) = self.bd.host.clone() else { return };
        let Some(pl) = i32::try_from(n).ok().and_then(|n| self.disc.playlist(n)).cloned().filter(|p| !p.items.is_empty()) else {
            self.warn(&format!("a BD-J application asked for playlist {n}, which the disc doesn't have"));
            host.send("playfailed no-such-playlist");
            return;
        };
        let mut item = usize::try_from(item).ok().filter(|i| *i < pl.items.len()).unwrap_or(0);
        let mut t = 0u32;
        if let Some(m) = usize::try_from(mark).ok().and_then(|m| pl.marks.get(m)).filter(|m| m.item < pl.items.len()) {
            (item, t) = (m.item, m.time);
        }
        let mut step = self.nav.play_playlist(&pl, item, t);
        step.item_only = false;
        step.still_sec = 0.0;
        step.menu = false;
        self.seek_to = at;
        self.serial += 1;
        self.step = Some(step.clone());
        let mut p = Presentation { serial: self.serial, ..Presentation::default() };
        let res = if self.disc.playlist_duration(&pl) >= 300.0 {
            self.build_title(&step, &mut p)
        } else {
            self.menu = None;
            self.build_menu(&step, &mut p)
        };
        if let Err(e) = res {
            self.warn(&format!("could not play what a BD-J application asked for (playlist {n}): {e}"));
            host.send("playfailed cannot-play");
            return;
        }
        self.current = Some(self.bdj_over(p));
        let laid = self.layout(&pl, None);
        let marks: Vec<String> = pl
            .marks
            .iter()
            .filter_map(|m| {
                laid.find(m.item).map(|pi| format!("{:.3}", pi.start + (i64::from(m.time) - i64::from(pi.start_pts)) as f64 / 45000.0))
            })
            .collect();
        let items: Vec<String> = laid.items.iter().map(|pi| format!("{:.3}", pi.start)).collect();
        host.send(&format!("plinfo {} {:.3} {} {}", pl.number, laid.duration, or_dash(marks.join(",")), or_dash(items.join(","))));
        self.kick();
    }

    /// Handles an action while the applications are on screen; `None` is for what the navigator
    /// should do instead.
    pub(crate) fn bdj_action(&mut self, a: &Action) -> Option<Presentation> {
        if !self.bd.active || self.current.as_ref()?.bdj.is_none() {
            return None;
        }
        let host = self.bd.host.clone()?;
        match a.kind.as_str() {
            "tick" => {
                if a.position_sec > 0.0 {
                    host.send(&format!("time {:.3}", a.position_sec));
                }
            }
            "ended" => host.send("ended"),
            "key" => {
                if let Some(code) = bdj_key(&a.key) {
                    host.send(&format!("key {code}"));
                }
            }
            "pointer" => {
                // A tap on the picture, for applications that take a pointer. Elsewhere it's nothing.
                if self.bd.pointer && a.x >= 0 && a.y >= 0 && a.x < BDJ_WIDTH && a.y < BDJ_HEIGHT {
                    host.send(&format!("pointer {} {}", a.x, a.y));
                }
            }
            // The title keeps its menu to itself when its object masks the menu call.
            "menu" if self.bd.obj.as_ref().is_some_and(|o| o.menu_call_mask) => {}
            _ => return None,
        }
        self.current.clone()
    }

    /// Ends the applications when the disc moves on to something else.
    pub(crate) fn leave_bdj(&mut self) {
        if self.bd.active {
            self.bd.active = false;
            if let Some(l) = &self.bd.link {
                l.set_active(false);
            }
            if let Some(h) = &self.bd.host {
                h.send("stopapps");
            }
            self.kick();
        }
    }

    /// Ends Java with the session and removes its working files.
    pub(crate) fn close_bdj(&mut self) {
        self.bd.active = false;
        self.bd.generation += 1;
        if let Some(h) = self.bd.host.take() {
            h.close();
        }
        if let Some(l) = &self.bd.link {
            l.set_active(false);
            l.set_host(None);
            l.set_tx(None);
        }
    }
}

/// Follows one process's applications: what they ask for is carried out one request at a time, at a
/// steady pace for the kinds that start something expensive, and only the newest of those. It also
/// ends a process nobody has asked about for [`BDJ_IDLE`].
fn event_loop(me: Weak<Mutex<Core>>, link: Arc<Link>, rx: Receiver<JavaEvent>, generation: u64) {
    loop {
        let e = match rx.recv_timeout(link.look_every()) {
            Ok(e) => e,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                if link.unwatched()
                    && let Some(core) = me.upgrade()
                {
                    let mut c = lock(&core);
                    if c.bd.generation == generation
                        && let Some(h) = c.bd.host.clone()
                    {
                        c.bd.limit = "nobody was watching".to_string();
                        h.close();
                    }
                }
                continue;
            }
        };
        if let Some(i) = pending_slot(&e.kind) {
            if link.pending[i].fetch_sub(1, Ordering::SeqCst) > 1 {
                continue; // a newer one is on its way
            }
            let Some(core) = me.upgrade() else { return };
            let last = lock(&core).bd.last_go;
            if let Some(wait) = last.and_then(|t| BDJ_PACE.checked_sub(t.elapsed())) {
                std::thread::sleep(wait);
            }
            lock(&core).bd.last_go = Some(Instant::now());
        }
        let Some(core) = me.upgrade() else { return };
        // What's in an event came from a disc: a panic on one is reported, and the disc carries on.
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut c = lock(&core);
            if c.bd.generation == generation {
                c.bdj_event(&e);
                c.publish();
            }
        }));
        if res.is_err() {
            link.note(&format!("a BD-J event ({}) could not be handled", e.kind));
        }
        if e.kind == "exit" {
            return;
        }
    }
}

/// The viewer's keys, as the applications know them.
fn bdj_key(key: &str) -> Option<i64> {
    Some(match key {
        "up" => 38,
        "down" => 40,
        "left" => 37,
        "right" => 39,
        "enter" | "ok" | "select" => 10,
        "red" => 403,
        "green" => 404,
        "yellow" => 405,
        "blue" => 406,
        "play" => 415,
        "stop" => 413,
        "pause" => 19,
        "ff" => 417,
        "rew" => 412,
        "next" => 425,
        "prev" => 424,
        "popup" | "menu" => 461,
        k if k.len() == 6 && k.starts_with("digit") => 48 + i64::from(k.as_bytes()[5].checked_sub(b'0').filter(|d| *d <= 9)?),
        _ => return None,
    })
}

#[cfg(test)]
impl Core {
    pub(crate) fn java_on_screen(&mut self, on: bool) {
        self.bd.active = on;
        if let Some(l) = &self.bd.link {
            l.set_active(on);
        }
        if on {
            if let Some(p) = self.current.take() {
                self.current = Some(self.bdj_over(p));
            }
        } else if let Some(p) = self.current.as_mut() {
            p.bdj = None;
        }
    }
}
