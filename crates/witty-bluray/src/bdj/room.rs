// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's Java in a room: the server starts it, closed all round, and this program only has the two ends of its
//! channel. Whoever embeds the engine says how a room is asked for ([`RoomHost`]); the module asks its server. Where the
//! server can't close a room, nothing starts, and this program never starts Java itself instead.
//!
//! This program isn't told the number of a process in a room, so it can't look at what the process uses. On Linux the
//! platform inside says so each second (`usage`), before its first word and as long as it runs; a room that says nothing
//! is ended. The server holds the room's memory, processor time, threads, programs and its time whatever is said, on every
//! system.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use super::confine::Places;
use super::proc::{Ended, LOOK, Process, Started};

/// What a room is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAsk {
    /// The folder of the Java runtime, in the package. Its `bin/java` is the program.
    pub runtime: PathBuf,
    /// What else it may read: paths in the module's data folder, with forward slashes.
    pub read: Vec<String>,
    /// The one folder it may write, in the module's data folder.
    pub write: String,
    /// The program's arguments.
    pub args: Vec<String>,
}

/// A room that runs, and the two ends of its channel.
pub struct RoomOpened {
    /// Its id.
    pub id: String,
    /// Where the program finds the runtime's folder and then each entry of `read`.
    pub read: Vec<PathBuf>,
    /// Where it finds the folder it may write.
    pub write: PathBuf,
    /// What the program reads.
    pub stdin: Box<dyn Write + Send>,
    /// What the program says.
    pub stdout: Box<dyn Read + Send>,
}

/// How a room ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomOver {
    /// By itself and well, or because it was asked to.
    pub ok: bool,
    /// How, in a few words.
    pub text: String,
    /// The end of what the program wrote to its error stream.
    pub log: String,
}

/// Asks for rooms. All of it is called from threads that may wait.
pub trait RoomHost: std::fmt::Debug + Send + Sync {
    /// Whether this computer can close a room, or what it lacks.
    fn support(&self) -> Result<(), String>;
    /// Starts the package's Java in a room and opens its channel.
    fn open(&self, ask: &RoomAsk) -> io::Result<RoomOpened>;
    /// How the room ended, once that was heard.
    fn over(&self, id: &str) -> Option<RoomOver>;
    /// Asks for the room's end. False when there is no such room any more.
    fn stop(&self, id: &str) -> io::Result<bool>;
}

/// How rooms are asked for, and the module's data folder that paths are named in.
#[derive(Debug, Clone)]
pub(crate) struct Way {
    pub host: Arc<dyn RoomHost>,
    pub data: PathBuf,
}

/// The program's last argument in a room: it says what it uses, and prints over the channel.
pub(crate) const IN_ROOM: &str = "room";
/// Whether the platform can say here what it uses.
pub(crate) const SAYS_USAGE: bool = cfg!(target_os = "linux");
/// The longest a room may go without saying what it uses.
pub(crate) const USAGE_WITHIN: Duration = Duration::from_secs(15);
/// How long a room that stopped talking has before it is asked to end.
const LEAVES_WITHIN: Duration = Duration::from_secs(2);
/// How long a room may take to be gone: the server gives it five seconds, and clears up.
const GONE_WITHIN: Duration = Duration::from_secs(12);
/// How often it is asked again.
const ASK_EVERY: Duration = Duration::from_millis(250);

/// Java's process in a room, known by the room's id alone.
pub(crate) struct InRoom {
    host: Arc<dyn RoomHost>,
    id: String,
    /// Its output has ended.
    quiet: Arc<AtomicBool>,
    quiet_since: Option<Instant>,
    asked: Option<Instant>,
    /// There is no such room any more, since then.
    missing: Option<Instant>,
    over: Option<(bool, String)>,
    log: Option<SyncSender<String>>,
}

impl InRoom {
    fn finish(&mut self, o: RoomOver) {
        if let Some(l) = self.log.take() {
            let _ = l.try_send(o.log);
        }
        self.over = Some((o.ok, o.text));
    }

    fn ask(&mut self) -> io::Result<()> {
        if self.asked.is_none_or(|a| a.elapsed() >= ASK_EVERY) {
            self.asked = Some(Instant::now());
            if !self.host.stop(&self.id)? {
                self.missing.get_or_insert_with(Instant::now);
            }
        }
        Ok(())
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<Ended>> {
        if self.over.is_none() {
            if let Some(o) = self.host.over(&self.id) {
                self.finish(o);
            } else if self.missing.is_some_and(|m| m.elapsed() >= Duration::from_secs(1)) {
                // It is gone, and how was never heard.
                self.finish(RoomOver { ok: false, text: "it is gone".into(), log: String::new() });
            } else if self.quiet.load(Ordering::SeqCst) && self.quiet_since.get_or_insert_with(Instant::now).elapsed() >= LEAVES_WITHIN {
                self.ask()?;
            }
        }
        Ok(self.over.as_ref().map(|(ok, text)| Ended { ok: *ok, text: text.clone() }))
    }

    /// Has it ended, and waits until it is gone: only then are its files anybody else's.
    pub(crate) fn end(&mut self) -> io::Result<Ended> {
        let until = Instant::now() + GONE_WITHIN;
        loop {
            if let Some(e) = self.try_wait()? {
                return Ok(e);
            }
            if Instant::now() >= until {
                return Err(io::Error::other("the room did not end"));
            }
            self.ask()?;
            std::thread::sleep(LOOK);
        }
    }
}

/// The channel's reading end, which notes when it ends.
struct Heard {
    from: Box<dyn Read + Send>,
    quiet: Arc<AtomicBool>,
}

impl Read for Heard {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf);
        if !buf.is_empty() && !matches!(&n, Ok(1..)) && !matches!(&n, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
            self.quiet.store(true, Ordering::SeqCst);
        }
        n
    }
}

impl Drop for Heard {
    fn drop(&mut self) {
        self.quiet.store(true, Ordering::SeqCst);
    }
}

/// A room's error stream: its end, once the room is over.
struct Last {
    rx: Receiver<String>,
    text: Option<io::Cursor<Vec<u8>>>,
}

impl Read for Last {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.text.get_or_insert_with(|| io::Cursor::new(self.rx.recv().unwrap_or_default().into_bytes())).read(buf)
    }
}

/// A path of the module's data folder as the server is told it.
fn within(data: &Path, p: &Path) -> io::Result<String> {
    let odd = || io::Error::other("a path that isn't in the module's data folder");
    let rel = p.strip_prefix(data).map_err(|_| odd())?;
    let parts: Option<Vec<&str>> =
        rel.components().map(|c| if let std::path::Component::Normal(n) = c { n.to_str() } else { None }).collect();
    parts.filter(|p| !p.is_empty()).map(|p| p.join("/")).ok_or_else(odd)
}

/// Starts Java in a room of the server's: it reads its own runtime, the platform and the disc's program, and writes
/// one folder, which holds its storage and temporary area. `places` are full paths without links.
pub(crate) fn start(way: &Way, java: &Path, args: &[String], places: &Places) -> io::Result<Started> {
    if !super::here::may_start_in_room() {
        return Err(io::Error::other(super::CANT_RUN));
    }
    way.host.support().map_err(io::Error::other)?;
    let own = places.store.parent().filter(|p| places.temp.parent() == Some(*p)).ok_or(io::ErrorKind::InvalidInput)?;
    let runtime = java.parent().and_then(Path::parent).ok_or(io::ErrorKind::InvalidInput)?;
    let ask = RoomAsk {
        runtime: runtime.to_path_buf(),
        read: vec![within(&way.data, &places.jar)?, within(&way.data, &places.disc)?],
        write: within(&way.data, own)?,
        args: args.to_vec(),
    };
    let r = way.host.open(&ask)?;
    let quiet = Arc::new(AtomicBool::new(false));
    let (log, rx) = sync_channel(1);
    let mut process = InRoom {
        host: way.host.clone(),
        id: r.id,
        quiet: quiet.clone(),
        quiet_since: None,
        asked: None,
        missing: None,
        over: None,
        log: Some(log),
    };
    // Its arguments name these places: where the room has them elsewhere, it isn't the room that was asked for.
    if r.read != [runtime, &places.jar, &places.disc] || r.write != own {
        let _ = process.end();
        return Err(io::Error::other("the room has its files elsewhere"));
    }
    Ok(Started {
        process: Process::Room(process),
        stdin: r.stdin,
        stdout: Box::new(Heard { from: r.stdout, quiet }),
        stderr: Box::new(Last { rx, text: None }),
    })
}

/// What the platform says it uses: bytes held, milliseconds of processor time, threads.
pub(crate) fn said_usage(w: &[&str]) -> Option<super::ProcUsage> {
    let n = |s: &str| (s.len() <= 19 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u64>().ok()).flatten();
    let [memory, cpu, threads] = w else { return None };
    let u = super::ProcUsage { memory: n(memory)?, cpu: Duration::from_millis(n(cpu)?), threads: usize::try_from(n(threads)?).ok()? };
    // A program that runs holds something, and has a thread.
    (u.memory > 0 && u.threads > 0).then_some(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_inside_the_data_folder() {
        let d = Path::new("/data/m");
        assert_eq!(within(d, Path::new("/data/m/bdj/x.jar")).unwrap(), "bdj/x.jar");
        for bad in ["/data/m", "/data/other", "/data/m/../other", "bdj"] {
            assert!(within(d, Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_it_uses_is_three_numbers() {
        let u = said_usage(&["1048576", "1500", "20"]).unwrap();
        assert_eq!((u.memory, u.cpu, u.threads), (1 << 20, Duration::from_millis(1500), 20));
        for bad in [
            &["1", "2"][..],
            &["1", "2", "3", "4"],
            &["-1", "2", "3"],
            &["1", "x", "3"],
            &["0", "2", "3"],
            &["1", "2", "0"],
            &["1", "", "3"],
        ] {
            assert!(said_usage(bad).is_none(), "{bad:?}");
        }
    }
}
