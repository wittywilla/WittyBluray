// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The seam for a disc's Java applications (BD-J). This crate runs no Java: the Java port fills the
//! two traits below and calls [`BluraySession::attach_java`]. What lives here is what the session
//! itself decides about applications that are on screen: the graphics plane over a presentation, the
//! viewer's keys and taps going to them, and a tap reaching only applications that take a pointer.
//!
//! With no Java attached, a disc with BD-J titles plays from its playlists (see `present_bdj`) and
//! `Info::notes` says so.

use std::sync::Arc;

use witty_disc_session::{Action, Bdj, BdjView, Presentation};

use super::BluraySession;

/// Size of the applications' graphics plane.
pub const BDJ_WIDTH: i64 = 1920;
/// Size of the applications' graphics plane.
pub const BDJ_HEIGHT: i64 = 1080;

/// Something an application asked for: play, stop, pause, resume, seek, rate, video, sound, psr, gpr,
/// title, appstarted, appfailed, pointer and so on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaEvent {
    /// What was asked for.
    pub kind: String,
    /// Its arguments, as text.
    pub args: Vec<String>,
}

/// One running Java process with one disc's applications, as the session talks to it.
pub trait JavaHost: Send {
    /// Sends the applications one line (`key 38`, `pointer 960 540`, `time 12.500`, `ended`, ...).
    fn send(&mut self, line: &str);
    /// Wakes whoever waits on the applications' changes: the session changed what a player sees.
    fn kick(&self);
}

/// A session's Java side.
#[derive(Default)]
pub(crate) struct BdjState {
    /// The running applications' process, once the Java port attached one.
    pub host: Option<Box<dyn JavaHost>>,
    /// What a player waits on: the applications' changes and graphics.
    pub poll: Option<Arc<dyn Bdj>>,
    /// The current presentation belongs to the applications.
    pub active: bool,
    /// The applications listen for a pointer, so taps on the picture reach them.
    pub pointer: bool,
    /// Where the applications put the video on a 1920 by 1080 frame.
    pub video: Vec<i64>,
}

fn arg_int(a: &[String], i: usize) -> i64 {
    a.get(i).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
}

impl BluraySession {
    /// Gives the session the disc's running Java applications. `poll` is what `Session::bdj` hands a
    /// player.
    pub fn attach_java(&mut self, host: Box<dyn JavaHost>, poll: Arc<dyn Bdj>) {
        self.bd.host = Some(host);
        self.bd.poll = Some(poll);
    }

    /// Says the applications are on screen (or not): their graphics plane goes over the current
    /// presentation, and the viewer's keys go to them.
    pub fn java_on_screen(&mut self, on: bool) {
        self.bd.active = on;
        if on {
            if let Some(p) = self.current.take() {
                self.current = Some(self.bdj_over(p));
            }
        } else if let Some(p) = self.current.as_mut() {
            p.bdj = None;
        }
    }

    /// Carries out what an application asked for, as far as this crate goes: where the video is and
    /// whether the applications take a pointer. Everything here came from disc code, so numbers are
    /// checked. Returns false for the requests the Java port handles itself.
    pub fn java_event(&mut self, e: &JavaEvent) -> bool {
        match e.kind.as_str() {
            "video" => {
                if e.args.len() == 4 {
                    let (x, y, w, h) = (arg_int(&e.args, 0), arg_int(&e.args, 1), arg_int(&e.args, 2), arg_int(&e.args, 3));
                    if x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= BDJ_WIDTH && y + h <= BDJ_HEIGHT {
                        self.bd.video = vec![x, y, w, h];
                        if let Some(v) = self.current.as_mut().and_then(|p| p.bdj.as_mut()) {
                            v.video = vec![x, y, w, h];
                        }
                        self.kick();
                    }
                }
                true
            }
            "pointer" => {
                // Whether the applications listen for a pointer: only then does a tap reach them.
                let on = arg_int(&e.args, 0) == 1;
                if on != self.bd.pointer {
                    self.bd.pointer = on;
                    if let Some(v) = self.current.as_mut().and_then(|p| p.bdj.as_mut()) {
                        v.pointer = on;
                    }
                    self.kick();
                }
                true
            }
            _ => false,
        }
    }

    fn kick(&self) {
        if let Some(h) = &self.bd.host {
            h.kick();
        }
    }

    /// Marks a presentation as having the applications' graphics plane over it.
    pub(crate) fn bdj_over(&self, mut p: Presentation) -> Presentation {
        if self.bd.host.is_some() || self.bd.active {
            p.bdj = Some(BdjView { video: self.bd.video.clone(), pointer: self.bd.pointer });
        }
        p
    }

    /// Handles an action while the applications are on screen; `None` is for what the navigator
    /// should do instead.
    pub(crate) fn bdj_action(&mut self, a: &Action) -> Option<Presentation> {
        if !self.bd.active || self.bd.host.is_none() || self.current.as_ref()?.bdj.is_none() {
            return None;
        }
        let cur = self.current.clone();
        let host = self.bd.host.as_mut()?;
        match a.kind.as_str() {
            "tick" => {
                if a.position_sec > 0.0 {
                    host.send(&format!("time {:.3}", a.position_sec));
                }
                cur
            }
            "ended" => {
                host.send("ended");
                cur
            }
            "key" => {
                if let Some(code) = bdj_key(&a.key) {
                    host.send(&format!("key {code}"));
                }
                cur
            }
            "pointer" => {
                // A tap on the picture, for applications that take a pointer. Elsewhere it's nothing.
                if self.bd.pointer && a.x >= 0 && a.y >= 0 && a.x < BDJ_WIDTH && a.y < BDJ_HEIGHT {
                    host.send(&format!("pointer {} {}", a.x, a.y));
                }
                cur
            }
            _ => None,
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
