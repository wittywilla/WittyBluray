// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A libbluray the owner installed gives a second opinion on a disc's titles, from the module's third
//! process, `libbluray`, never from the main one: a library that misbehaves takes down only that process.
//! It runs only when an administrator granted the `libraries` permission; without it the host never starts
//! it and refuses the link (403 WM2003). It starts when it is asked something and stops when it has been
//! idle a while.
//!
//! The process never sees the host's media. For a disc policy allows (not encrypted, no AACS or BD+
//! folder: checked here first, so an encrypted disc never starts the process), the main process copies the
//! disc's navigation files into `data/libbluray/<session>/BDMV` ([`libbluray::export`]), asks over the
//! route `libblurayLink`, and removes the folder once it has the answer. The process asks the host where
//! libbluray is (`findLibrary`), loads exactly that file and opens the folder with it.
//!
//! One question and one answer, as JSON text, at most 1 MB: `{"t":"capability"}` is answered with
//! `{"t":"cap", ...}` and `{"t":"read","dir":"<session>"}` with `{"t":"info", ...}`; either may be
//! `{"t":"failed","why":"...","code":"permission|missing|error"}`.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use witty::{Cx, HostClient, HostSockets, Message, Problem, Socket};
use witty_bluray::{
    Disc,
    heuristics::SecondOpinion,
    libbluray::{self, Cap, Info, Lib},
};

use crate::model::SecondState;

/// The route both processes speak over.
pub const LINK_OPERATION: &str = "libblurayLink";
/// The process, as the manifest names it.
pub const PROCESS: &str = "libbluray";
/// The library, as the manifest's `libraries` permission names it.
pub const LIBRARY: &str = "libbluray";
/// Where the main process puts a disc's navigation files for the process, in the data folder.
pub const FOLDER: &str = "libbluray";

/// Why there is no second opinion: the administrator didn't grant the permission.
pub const PERMISSION: &str = "WittyBluray needs the libbluray permission, which an administrator hasn't granted";
/// Why there is no second opinion: no libbluray on the machine.
pub const MISSING: &str = "libbluray not installed on this machine";
/// Why there is no second opinion: the setting is off.
pub const OFF: &str = "the second opinion is turned off in settings";
/// Why an encrypted disc has no second opinion (BLU-050).
pub const ENCRYPTED: &str = "encrypted discs aren't compared with libbluray: nothing here decrypts";

/// The most a message may hold, as the host allows.
const MAX_MESSAGE: usize = 1 << 20;
/// How long the process may take to answer, started or not.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// How long what the process said of the library is believed: someone may install one, or grant the
/// permission, while the server runs; the settings' status asks again every time.
const BELIEVED: Duration = Duration::from_secs(5 * 60);

/// What the main process asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Ask {
    /// Which libbluray is there to ask.
    Capability,
    /// Its reading of the disc whose navigation files are in `data/libbluray/<dir>`.
    Read {
        /// The session's folder.
        dir: String,
    },
}

/// Why the process couldn't answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Code {
    /// The `libraries` permission was refused.
    Permission,
    /// libbluray isn't installed.
    Missing,
    /// Anything else.
    Error,
}

/// What the process answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Said {
    /// The libbluray there is.
    Cap(Cap),
    /// What it read.
    Info(Info),
    /// Why not.
    Failed {
        /// In words.
        why: String,
        /// What kind of failure.
        code: Code,
    },
}

fn failed(code: Code, why: impl Into<String>) -> Said {
    Said::Failed { why: why.into(), code }
}

// ---- the main process's side

/// Opens the link, asking again a few times when a process the host has only just started can't be
/// reached yet (WM3005, 503).
async fn open(host: &HostClient) -> Result<Socket, Problem> {
    let mut tries = 0;
    loop {
        match host.socket(LINK_OPERATION, &[], &[]).await {
            Err(p) if p.code == "WM3005" && p.status == 503 && tries < 5 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(200 * tries)).await;
            }
            r => return r,
        }
    }
}

/// What is known of the library: whether one can be asked, its version, or why not, and when that was
/// heard.
static KNOWN: Mutex<Option<(Instant, SecondState)>> = Mutex::new(None);

/// Asks the process one question. Every failure is an answer, in words. What it says of the library is
/// remembered for the page's rows.
pub async fn ask(host: &HostClient, q: &Ask) -> Said {
    let said = match open(host).await {
        // Without the permission the host never starts the process.
        Err(p) if p.status == 403 && p.code == "WM2003" => failed(Code::Permission, PERMISSION),
        Err(p) => failed(Code::Error, format!("the libbluray process couldn't be reached: {p}")),
        Ok(mut s) => match s.send(serde_json::to_string(q).unwrap_or_default()).await {
            Err(p) => failed(Code::Error, format!("the libbluray process couldn't be asked: {p}")),
            Ok(()) => match tokio::time::timeout(ANSWER_WITHIN, s.recv()).await {
                Ok(Some(Message::Text(t))) => serde_json::from_str(&t)
                    .unwrap_or_else(|e| failed(Code::Error, format!("the libbluray process said something unexpected: {e}"))),
                Ok(Some(Message::Binary(_))) => failed(Code::Error, "the libbluray process said something unexpected"),
                Ok(None) => failed(Code::Error, "the libbluray process stopped before it answered"),
                Err(_) => failed(Code::Error, "libbluray didn't answer within a minute"),
            },
        },
    };
    let known = match &said {
        Said::Cap(c) => Some(found(c)),
        Said::Info(i) => Some(SecondState { enabled: false, available: true, version: i.version.clone(), reason: String::new() }),
        Said::Failed { why, code: Code::Permission | Code::Missing } => Some(not_found(why)),
        _ => None,
    };
    if let Some(k) = known {
        *KNOWN.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), k));
    }
    said
}

fn found(c: &Cap) -> SecondState {
    SecondState { enabled: false, available: c.available, version: c.version.clone(), reason: c.reason.clone() }
}

fn not_found(why: &str) -> SecondState {
    SecondState { enabled: false, available: false, version: String::new(), reason: why.into() }
}

/// Whether a libbluray can be asked: asked of the process when `fresh`, or when nothing recent is known.
/// The setting's state is the caller's to fill in.
pub async fn availability(host: &HostClient, fresh: bool) -> SecondState {
    if !fresh
        && let Some((at, k)) = KNOWN.lock().unwrap_or_else(PoisonError::into_inner).clone()
        && at.elapsed() < BELIEVED
    {
        return k;
    }
    match ask(host, &Ask::Capability).await {
        Said::Cap(c) => found(&c),
        Said::Failed { why, .. } => not_found(&why),
        Said::Info(_) => not_found("the libbluray process said something unexpected"),
    }
}

/// A folder's name for one question, unique in this process.
fn session_name() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{t:x}-{n}")
}

/// Whether a session's folder name is one the main process makes: a disc can't name a path.
pub fn valid_name(dir: &str) -> bool {
    !dir.is_empty() && dir.len() <= 64 && dir.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// libbluray's reading of a disc, for the ranking, from one of the engine's threads (not the runtime's):
/// the disc's navigation files are put in the data folder, the process is asked, and the folder goes again.
/// The disc must be one policy allows; this checks again, and refuses one that isn't.
pub fn second_opinion(d: &Disc) -> Result<SecondOpinion, String> {
    reading(d).map(|info| info.second_opinion())
}

/// libbluray's whole reading of a disc (its titles, their lengths, chapters and angles, and its feature),
/// as [`second_opinion`] asks it; the disc check compares it with WittyBluray's.
pub fn reading(d: &Disc) -> Result<libbluray::Info, String> {
    libbluray::allowed(d).map_err(|_| ENCRYPTED.to_string())?;
    let (host, rt) = crate::java_link::main_host().ok_or("the module's main process hasn't started")?;
    let data = witty::data().ok_or("the module has no data folder to put the disc's files in")?;
    let name = session_name();
    let dir = data.join(FOLDER).join(&name);
    let said = (|| {
        libbluray::export(d, &dir).map_err(|e| e.to_string())?;
        let (tx, rx) = std::sync::mpsc::channel();
        rt.spawn(async move {
            let _ = tx.send(ask(&host, &Ask::Read { dir: name }).await);
        });
        rx.recv_timeout(ANSWER_WITHIN * 2).map_err(|_| "libbluray didn't answer".to_string())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    match said? {
        Said::Info(info) => Ok(info),
        Said::Failed { why, .. } => Err(why),
        Said::Cap(_) => Err("the libbluray process said something unexpected".into()),
    }
}

// ---- the `libbluray` process

/// The `libbluray` process: answers each link with what libbluray says.
pub async fn run_libbluray() -> std::process::ExitCode {
    witty::Module::new().socket(LINK_OPERATION, answer).run().await
}

/// One link, on the process's side: each question gets one answer.
async fn answer(cx: Cx, mut s: Socket) -> Result<(), Problem> {
    while let Some(m) = s.recv().await {
        let said = match m {
            Message::Text(t) => match serde_json::from_str::<Ask>(&t) {
                Ok(q) => answer_one(&cx, q).await,
                Err(e) => failed(Code::Error, format!("not a question this process knows: {e}")),
            },
            Message::Binary(_) => failed(Code::Error, "not a question this process knows"),
        };
        s.send(fit(said)).await?;
    }
    Ok(())
}

async fn answer_one(cx: &Cx, q: Ask) -> Said {
    let lib = match library(cx).await {
        Ok(l) => l,
        Err(s) => return s,
    };
    match q {
        Ask::Capability => Said::Cap(libbluray::capability(lib.as_ref())),
        Ask::Read { dir } => {
            let Some(data) = witty::data().filter(|_| valid_name(&dir)) else {
                return failed(Code::Error, "no such disc folder");
            };
            let path = data.join(FOLDER).join(dir);
            match tokio::task::spawn_blocking(move || libbluray::read_folder(lib.as_ref(), &path)).await {
                Ok(Ok(info)) => Said::Info(info),
                Ok(Err(e)) => failed(Code::Error, e.to_string()),
                Err(e) => failed(Code::Error, format!("libbluray stopped: {e}")),
            }
        }
    }
}

/// The library this process loaded, and from where: it stays loaded while the process runs.
static LOADED: Mutex<Option<(String, Arc<dyn Lib>)>> = Mutex::new(None);

/// The library the host says is installed, loaded from exactly that file.
async fn library(cx: &Cx) -> Result<Arc<dyn Lib>, Said> {
    let path = match cx.host_as_module().find_library(LIBRARY).await {
        Ok(f) => f.path,
        Err(p) if p.status == 403 => return Err(failed(Code::Permission, PERMISSION)),
        Err(p) if p.status == 404 => return Err(failed(Code::Missing, MISSING)),
        Err(p) => return Err(failed(Code::Error, format!("the host didn't say where libbluray is: {p}"))),
    };
    if let Some((at, lib)) = LOADED.lock().unwrap_or_else(PoisonError::into_inner).clone()
        && at == path
    {
        return Ok(lib);
    }
    let p = path.clone();
    let lib = tokio::task::spawn_blocking(move || libbluray::load_path(&p))
        .await
        .map_err(|e| failed(Code::Error, format!("libbluray couldn't be loaded: {e}")))?
        .map_err(|why| failed(Code::Error, format!("libbluray couldn't be loaded: {why}")))?;
    *LOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some((path, lib.clone()));
    Ok(lib)
}

/// An answer as one message: a disc with so many titles that their chapters' times make it too large is
/// told without the times, and one that is too large even so is a failure, said.
pub fn fit(mut said: Said) -> String {
    loop {
        let t = serde_json::to_string(&said).unwrap_or_default();
        if t.len() <= MAX_MESSAGE {
            return t;
        }
        if let Said::Info(i) = &mut said
            && i.titles.iter().any(|t| !t.chapter_starts.is_empty())
        {
            i.titles.iter_mut().for_each(|t| t.chapter_starts.clear());
        } else {
            said = failed(Code::Error, "libbluray's answer was too large to pass on");
        }
    }
}

/// Removes what sessions of a process that ended left in the data folder.
pub async fn clean(data: &Path) {
    let _ = tokio::fs::remove_dir_all(data.join(FOLDER)).await;
}
