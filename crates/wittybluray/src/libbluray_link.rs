// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! libbluray gives a second opinion on a disc's titles, from the module's third process, `libbluray`: a
//! program of its own (`wittybluray-libbluray`) that ships with the module, so a fault in it takes down only
//! that process. It starts when it is asked something and stops when it has been idle a while.
//!
//! The process never sees the host's media. For a disc policy allows (not encrypted, no AACS or BD+
//! folder: checked here first, so an encrypted disc never starts the process), the main process copies the
//! disc's navigation files into `data/libbluray/<session>/BDMV` ([`libbluray::export`]), asks over the
//! route `libblurayLink` ([`libbluray::link`]), and removes the folder once it has the answer.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use witty::{HostClient, HostSockets, Message, Problem, Socket};
use witty_bluray::{
    Disc,
    heuristics::SecondOpinion,
    libbluray::{
        self, Cap,
        link::{Ask, FOLDER, LINK_OPERATION, Said},
    },
};

use crate::model::SecondState;

/// Why there is no second opinion: the setting is off.
pub const OFF: &str = "the second opinion is turned off in settings";
/// Why an encrypted disc has no second opinion (BLU-050).
pub const ENCRYPTED: &str = "encrypted discs aren't compared with libbluray: nothing here decrypts";

/// How long the process may take to answer, started or not.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// How long what the process said of the library is believed; the settings' status asks again every time.
const BELIEVED: Duration = Duration::from_secs(5 * 60);

/// Opens the link's socket.
async fn open(host: &HostClient) -> Result<Socket, Problem> {
    host.socket(LINK_OPERATION, &[], &[]).await
}

/// What is known of the library: whether one can be asked, its version, or why not, and when that was
/// heard.
static KNOWN: Mutex<Option<(Instant, SecondState)>> = Mutex::new(None);

/// Asks the process one question. Every failure is an answer, in words. What it says of the library is
/// remembered for the page's rows.
pub async fn ask(host: &HostClient, q: &Ask) -> Said {
    let said = match open(host).await {
        Err(p) => Said::failed(format!("the libbluray process couldn't be reached: {p}")),
        Ok(mut s) => match s.send(serde_json::to_string(q).unwrap_or_default()).await {
            Err(p) => Said::failed(format!("the libbluray process couldn't be asked: {p}")),
            Ok(()) => match tokio::time::timeout(ANSWER_WITHIN, s.recv()).await {
                Ok(Some(Message::Text(t))) => serde_json::from_str(&t)
                    .unwrap_or_else(|e| Said::failed(format!("the libbluray process said something unexpected: {e}"))),
                Ok(Some(Message::Binary(_))) => Said::failed("the libbluray process said something unexpected"),
                Ok(None) => Said::failed("the libbluray process stopped before it answered"),
                Err(_) => Said::failed("libbluray didn't answer within a minute"),
            },
        },
    };
    let known = match &said {
        Said::Cap(c) => Some(found(c)),
        Said::Info(i) => Some(SecondState { enabled: false, available: true, version: i.version.clone(), reason: String::new() }),
        Said::Failed { .. } => None,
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
        Said::Failed { why } => not_found(&why),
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
        Said::Failed { why } => Err(why),
        Said::Cap(_) => Err("the libbluray process said something unexpected".into()),
    }
}

/// Removes what sessions of a process that ended left in the data folder.
pub async fn clean(data: &Path) {
    let _ = tokio::fs::remove_dir_all(data.join(FOLDER)).await;
}
