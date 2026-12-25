// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One running Java process with one disc's applications, and the pipe protocol it speaks.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::confine::{OWN, Places};
use super::handed::Starter;
use super::limits::{self, Limits, Watch};
use super::{HEIGHT, Java, WIDTH, jvm_args, proc, write_runtime};
use super::{keep, room, said};
use crate::bdjo::{BDJObject, safe_name};
use crate::open::Disc;
use crate::vm::Registers;
use crate::{Error, Result};

/// Something the applications asked for: play, stop, pause, resume, seek, rate, video, sound, psr, gpr,
/// title, appstarted, appfailed, appdestroyed, limit, exit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// What was asked for.
    pub kind: String,
    /// Its arguments, as text.
    pub args: Vec<String>,
}

/// What hears the process: all of it may be called from threads of the host's own.
type OnEvent = Box<dyn Fn(Event) + Send + Sync>;
type OnFrame = Box<dyn Fn(i64) + Send + Sync>;
type OnLog = Box<dyn Fn(&str) + Send + Sync>;
type OnExit = Box<dyn Fn(Option<String>, bool) + Send + Sync>;

/// What starts a host.
pub struct Options {
    /// The Java to run.
    pub java: Java,
    /// Holds the runtime's jar.
    pub cache_dir: PathBuf,
    /// This session's: the disc's program files and temporary area, removed on close.
    pub work_dir: PathBuf,
    /// Where discs' bookmarks and scores are kept between sessions, each disc's in a folder of its own ([`super::keep`]).
    pub keep_dir: PathBuf,
    /// Hears what the applications ask for.
    pub on_event: Option<OnEvent>,
    /// Hears the number of each new picture.
    pub on_frame: Option<OnFrame>,
    /// Hears what the process prints.
    pub log: Option<OnLog>,
    /// Ends the process when it uses too much; `None` means [`Limits::default`].
    pub limits: Option<Limits>,
    /// Hears how the process ended, once it has. `stopped` means `close` asked it to go; otherwise
    /// it ended by itself, or sent something it shouldn't.
    pub on_exit: Option<OnExit>,
    /// Has the server start Java in a room, in place of this program.
    pub(crate) way: Option<room::Way>,
    /// Has a program outside this one's box start Java and hand over its pipes (see [`Starter`]).
    pub starter: Option<Arc<dyn Starter>>,
    /// One of the two walls taken away, for the tests that try the other by itself. No other build has this.
    #[cfg(test)]
    pub(crate) without: Without,
}

/// See [`Options::without`].
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Without {
    Nothing,
    /// The box round Java's process.
    Box,
    /// The platform's own rules: a plain program is in its place.
    Rules,
    Both,
}

impl Options {
    /// Options with nothing listening.
    pub fn new(java: Java, cache_dir: PathBuf, work_dir: PathBuf, keep_dir: PathBuf) -> Self {
        Options {
            java,
            cache_dir,
            work_dir,
            keep_dir,
            on_event: None,
            on_frame: None,
            log: None,
            limits: None,
            on_exit: None,
            way: None,
            starter: None,
            #[cfg(test)]
            without: Without::Nothing,
        }
    }
}

#[derive(Default)]
struct Shared {
    /// RGBA, not premultiplied.
    frame: Vec<u8>,
    version: i64,
    changes: i64,
    png: Option<(Vec<u8>, i64)>,
    ready: bool,
    /// It ended before its first word: the box didn't let it start.
    #[cfg(windows)]
    never_ran: bool,
    done: bool,
    /// What Java in a room last said it uses, and when.
    uses: Option<(Instant, limits::ProcUsage)>,
}

enum Msg {
    Line(String),
    Quit,
}

struct Inner {
    o: Options,
    tx: SyncSender<Msg>,
    sh: Mutex<Shared>,
    cv: Condvar,
    /// `close` was called before the process ended by itself.
    closed: AtomicBool,
    /// It was ended for what it did: nothing it stored is kept.
    turned_out: AtomicBool,
    ended: AtomicBool,
    kill: Mutex<Option<Sender<()>>>,
    watch_stop: Mutex<Option<Sender<()>>>,
}

/// One running Java process with one disc's applications. Dropping it ends the process.
pub struct Host {
    i: Arc<Inner>,
    pid: u32,
}

/// Log limits: a disc's own printing costs it, not the host. Past the rate the pipe is read slowly,
/// which holds the disc's next print back.
const LOG_LINES_PER_SECOND: usize = 100;
const LOG_LINE_MAX: usize = 4 << 10;
/// Nothing real sends more than a few messages a second. Reading a flood slowly holds back the
/// disc that sends it, and the host's other work goes on.
const LINK_WINDOW: Duration = Duration::from_millis(100);
const LINES_PER_WINDOW: usize = 500;
/// And no more of the picture than this many times the whole of it: more than any screen shows.
const PLANES_PER_WINDOW: usize = 12;
/// The longest line the runtime may send.
const LINE_MAX: usize = 64 << 10;

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.sh.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn logf(&self, s: &str) {
        if let Some(l) = &self.o.log {
            l(s);
        }
    }

    fn notify(&self) {
        self.cv.notify_all();
    }

    /// `close`, or the process having ended by itself; whichever came first says how it ended.
    fn end(&self) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.tx.try_send(Msg::Quit);
        self.watch_stop.lock().unwrap_or_else(|e| e.into_inner()).take();
        // The reaper kills it after a moment's grace if it has not gone.
        if let Some(k) = self.kill.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = k.send(());
        }
    }
}

impl Host {
    /// Exports the disc's program files and starts Java. Returns when the runtime answers.
    pub fn start(d: &Disc, o: Options) -> Result<Host> {
        export_program(d, &o.work_dir)?;
        Host::start_exported(o)
    }

    /// Starts Java on a disc's program files [`export_program`] already put in `o.work_dir`: the process
    /// that runs Java need not read the disc. Returns when the runtime answers.
    pub fn start_exported(o: Options) -> Result<Host> {
        // A starter has its own platform: nothing this program wrote is run.
        let jar = if o.starter.is_some() { o.cache_dir.join("unused.jar") } else { write_runtime(&o.cache_dir)? };
        #[cfg(test)]
        if matches!(o.without, Without::Rules | Without::Both) {
            std::fs::copy(crate::tests::testdata("open.jar"), &jar)?;
        }
        let places = Places::of(jar, &o.work_dir);
        let (vfs, tmp, store) = (places.disc.clone(), places.temp.clone(), places.store.clone());
        if !vfs.join("BDMV").is_dir() {
            return Err(Error::other("the disc's program files aren't there"));
        }
        std::fs::create_dir_all(&tmp)?;
        let kept = o.keep_dir.join(keep::key(&vfs)?);
        if let Err(e) = keep::bring(&kept, &store)
            && let Some(l) = &o.log
        {
            l(&format!("the disc's bookmarks weren't read: {e}"));
        }
        // The run that proves a system tells its disc where everything is: that run's files, links as they are.
        #[cfg(all(feature = "trial", unix))]
        for e in std::fs::read_dir(o.cache_dir.join("trial")).into_iter().flatten().flatten() {
            match std::fs::read_link(e.path()) {
                Ok(to) => std::os::unix::fs::symlink(to, store.join(e.file_name()))?,
                Err(_) => std::fs::copy(e.path(), store.join(e.file_name())).map(drop)?,
            }
        }
        let mut args = jvm_args(&o.java.path, &places.jar);
        // No font of the computer's is in a room. On macOS the platform puts the runtime's own in their place.
        if cfg!(target_os = "macos") && o.way.is_some() {
            args.insert(1, "--add-exports=java.desktop/sun.font=ALL-UNNAMED".into());
        }
        args.push(format!("-Djava.io.tmpdir={}", tmp.display()));
        args.extend(["witty.bdj.Main".to_string(), vfs.display().to_string(), store.display().to_string(), tmp.display().to_string()]);
        if o.way.is_some() {
            args.push(room::IN_ROOM.to_string());
        }
        let limits = o.limits.unwrap_or_default();
        // A little above what the watch allows, so that the watch, which says why, is first.
        let most = (limits.memory > 0).then(|| limits.memory + limits.memory / 4);
        #[cfg(test)]
        let start = if matches!(o.without, Without::Box | Without::Both) { proc::start_without_box } else { proc::start };
        #[cfg(not(test))]
        let start = proc::start;
        let proc::Started { process, stdin, stdout, stderr } = match (&o.way, &o.starter) {
            (Some(w), _) => room::start(w, &o.java.path, &args, &places)?,
            (None, Some(s)) => {
                let session = o.work_dir.file_name().and_then(|n| n.to_str()).ok_or_else(|| Error::other("no usable session"))?;
                let p = s.start(session)?;
                proc::Started {
                    process: proc::Process::Handed(s.clone(), session.to_string()),
                    stdin: Box::new(p.stdin),
                    stdout: Box::new(p.stdout),
                    stderr: Box::new(p.stderr),
                }
            }
            (None, None) => start(&o.java.path, &args, &places, most)?,
        };
        let pid = process.id();
        let (tx, rx) = sync_channel::<Msg>(8192);
        let (ktx, krx) = channel::<()>();
        let (wtx, wrx) = channel::<()>();
        let work_dir = o.work_dir.clone();
        let i = Arc::new(Inner {
            o,
            tx,
            sh: Mutex::new(Shared { frame: vec![0; WIDTH * HEIGHT * 4], ..Shared::default() }),
            cv: Condvar::new(),
            closed: AtomicBool::new(false),
            turned_out: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            kill: Mutex::new(Some(ktx)),
            watch_stop: Mutex::new(Some(wtx)),
        });
        let h = Host { i: i.clone(), pid };
        // The process: ended on request, after a moment's grace, with what it started.
        {
            let i = i.clone();
            std::thread::spawn(move || reap(process, krx, &i, &work_dir, &kept));
        }
        {
            let i = i.clone();
            std::thread::spawn(move || drain_log(&i, stderr));
        }
        std::thread::spawn(move || write_pipe(stdin, rx));
        {
            let i = i.clone();
            std::thread::spawn(move || watch(&i, pid, limits, wrx));
        }
        {
            let i = i.clone();
            std::thread::spawn(move || read_pipe(&i, stdout));
        }
        // ready returns when the runtime answers.
        let end = Instant::now() + Duration::from_secs(30);
        let mut g = h.i.lock();
        loop {
            if g.ready {
                drop(g);
                return Ok(h);
            }
            if g.done {
                #[cfg(windows)]
                if g.never_ran {
                    return Err(Error::other(super::CANT_RUN_HERE));
                }
                drop(g);
                return Err(Error::other("the Java runtime exited at once"));
            }
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                drop(g);
                h.close();
                return Err(Error::other("the Java runtime did not start in time"));
            };
            g = h.i.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The process's id; 0 in a room.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Counts the frames so far.
    pub fn version(&self) -> i64 {
        self.i.lock().version
    }

    /// Wakes whoever waits in [`Host::wait_change`]: something other than the picture changed.
    pub fn kick(&self) {
        self.i.lock().changes += 1;
        self.i.notify();
    }

    /// The change count now (it moves with every picture and every `kick`).
    pub fn changes(&self) -> i64 {
        self.i.lock().changes
    }

    /// Returns a change count newer than `since`, or `since` when the wait runs out.
    pub fn wait_change(&self, since: i64, max: Duration) -> i64 {
        let end = Instant::now() + max;
        let mut g = self.i.lock();
        loop {
            if g.changes != since {
                return g.changes;
            }
            if g.done {
                return since;
            }
            let Some(left) = end.checked_duration_since(Instant::now()) else { return since };
            g = self.i.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The graphics plane as it stands now, as PNG, with the picture's number.
    pub fn png(&self) -> (Vec<u8>, i64) {
        let mut g = self.i.lock();
        if let Some((b, v)) = &g.png
            && *v == g.version
        {
            return (b.clone(), *v);
        }
        let mut out = Vec::with_capacity(WIDTH * HEIGHT / 8);
        let mut enc = png::Encoder::new(&mut out, WIDTH as u32, HEIGHT as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(&g.frame);
            let _ = w.finish();
        }
        let v = g.version;
        g.png = Some((out.clone(), v));
        (out, v)
    }

    /// Reads one pixel of the plane (for tests): r, g, b, a.
    pub fn pixel(&self, x: usize, y: usize) -> (u8, u8, u8, u8) {
        let g = self.i.lock();
        let o = (y * WIDTH + x) * 4;
        (g.frame[o], g.frame[o + 1], g.frame[o + 2], g.frame[o + 3])
    }

    /// Queues one line for the runtime.
    pub fn send(&self, line: &str) {
        if !said::may_go_in(line) {
            self.i.logf("a line that is no message wasn't sent to the BD-J runtime");
            return;
        }
        if self.i.tx.try_send(Msg::Line(line.to_string())).is_err() {
            self.i.logf("the link to the BD-J runtime is full; a message was lost");
        }
    }

    /// Sends every register, so the applications start from the player's state.
    pub fn sync(&self, r: &Registers) {
        for l in sync_lines(r) {
            self.send(&l);
        }
    }

    /// Ends what is running and starts a title's applications.
    pub fn start_title(&self, title: i64, o: &BDJObject) {
        for l in title_lines(title, o) {
            self.send(&l);
        }
    }

    /// Whether the process has ended.
    pub fn is_done(&self) -> bool {
        self.i.lock().done
    }

    /// Waits for the process to end, for as long as `max`; true when it has.
    pub fn wait_done(&self, max: Duration) -> bool {
        let end = Instant::now() + max;
        let mut g = self.i.lock();
        while !g.done {
            let Some(left) = end.checked_duration_since(Instant::now()) else { return false };
            g = self.i.cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }

    /// Ends the process and removes the session's files.
    pub fn close(&self) {
        self.i.closed.store(true, Ordering::SeqCst);
        self.i.end();
    }

    /// Java leaves by itself, with nobody having closed it.
    #[cfg(test)]
    pub(crate) fn send_raw_for_test(&self, line: &str) {
        let _ = self.i.tx.try_send(Msg::Line(line.to_string()));
    }

    /// The processor time and memory the process has now, for the diagnostic.
    pub fn usage(&self) -> Option<limits::ProcUsage> {
        if self.i.o.way.is_some() {
            return self.i.lock().uses.map(|(_, u)| u);
        }
        limits::usage(self.pid)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.close();
    }
}

/// Names that go on a line unescaped.
fn safe(s: &str) -> bool {
    safe_name(s) && s.len() <= 32
}

/// Escapes text as a query string does: letters, digits and `-_.~` stay, a space is `+`.
/// Puts a disc's program files (its BDMV folder's index, objects, JAR files and the like) in
/// `work_dir/vfs`, where [`Host::start_exported`] runs them from. A program over 1 GB is refused.
pub fn export_program(d: &Disc, work_dir: &Path) -> Result<()> {
    let vfs = work_dir.join("vfs");
    std::fs::create_dir_all(&vfs)?;
    d.export_program(&vfs, 1 << 30).map_err(|e| Error::other(format!("reading the disc's program: {e}")))
}

/// The lines that give the applications every register, so they start from the player's state.
pub fn sync_lines(r: &Registers) -> Vec<String> {
    let mut out: Vec<String> = r.psr.iter().enumerate().map(|(i, v)| format!("psr {i} {v}")).collect();
    out.extend(r.gpr.iter().enumerate().filter(|(_, v)| **v != 0).map(|(i, v)| format!("gpr {i} {v}")));
    out
}

/// An application's binding in a disc object when it ends with its title.
const TITLE_BOUND: i32 = 3;

/// The lines that move to a title's applications. What is running ends, but for an application that isn't bound to its
/// title (`keep`) and is listed again: it goes on, as it does on a player.
pub fn title_lines(title: i64, o: &BDJObject) -> Vec<String> {
    let mut out = vec!["retitle".to_string(), format!("title {title}")];
    out.extend(o.cache.iter().filter(|c| safe(&c.name)).map(|c| format!("cache {}", c.name)));
    for a in o.apps.iter().filter(|a| safe(&a.base_dir)) {
        let mut line = format!("app {} {} {} {} {} {}", a.org, a.id, a.control, a.priority, a.base_dir, query_escape(&a.initial_class));
        for p in &a.params {
            line.push(' ');
            line.push_str(&query_escape(p));
        }
        out.push(line);
        if a.binding != TITLE_BOUND {
            out.push(format!("keep {} {}", a.org, a.id));
        }
    }
    out.push("start".to_string());
    out
}

pub(crate) fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Owns the process: waits for it to end, or for the request to end it.
fn reap(mut process: proc::Process, krx: Receiver<()>, i: &Arc<Inner>, work_dir: &Path, kept: &Path) {
    let status = loop {
        match process.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Err(e) => break Err(e),
            Ok(None) => {}
        }
        match krx.recv_timeout(Duration::from_millis(20)) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                // `end` was called: it has half a second to leave by itself after "quit".
                let until = Instant::now() + Duration::from_millis(500);
                while Instant::now() < until && matches!(process.try_wait(), Ok(None)) {
                    std::thread::sleep(proc::LOOK);
                }
                break match process.try_wait() {
                    Ok(Some(s)) => Ok(s),
                    _ => process.end(),
                };
            }
        }
    };
    drop(process);
    let stopped = i.closed.load(Ordering::SeqCst);
    // Where it couldn't be seen to go, it may still write.
    let gone = status.is_ok() || i.o.way.is_none();
    let err = match status {
        Ok(s) if s.ok => None,
        Ok(s) => Some(s.text),
        Err(e) => Some(e.to_string()),
    };
    // The process is gone: so is whatever reads it.
    {
        let mut g = i.lock();
        #[cfg(windows)]
        {
            g.never_ran = err.as_deref().is_some_and(super::confine::sys::never_ran);
        }
        g.done = true;
    }
    i.notify();
    i.ended.store(true, Ordering::SeqCst);
    // The session is over once the process is; its files go after, before on_exit says so.
    if stopped
        && gone
        && !i.turned_out.load(Ordering::SeqCst)
        && let Err(e) = keep::keep(&work_dir.join(OWN).join("store"), kept)
    {
        i.logf(&format!("the disc's bookmarks weren't kept: {e}"));
    }
    keep::clear(work_dir);
    if let Some(f) = &i.o.on_exit {
        f(err, stopped);
    }
}

fn write_pipe(mut w: impl Write, rx: Receiver<Msg>) {
    while let Ok(m) = rx.recv() {
        match m {
            Msg::Line(l) => {
                if w.write_all(l.as_bytes()).and_then(|()| w.write_all(b"\n")).and_then(|()| w.flush()).is_err() {
                    return;
                }
            }
            Msg::Quit => {
                let _ = w.write_all(b"quit\n");
                let _ = w.flush();
                return;
            }
        }
    }
}

fn drain_log(i: &Inner, r: impl Read) {
    let mut br = BufReader::with_capacity(16 << 10, r);
    let mut window = Instant::now();
    let mut lines = 0usize;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        // At most one buffer of a line is kept; the rest of a long line is thrown away.
        match br.by_ref().take(LOG_LINE_MAX as u64).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if buf.last() != Some(&b'\n') {
            let mut skip = Vec::new();
            let _ = br.read_until(b'\n', &mut skip); // a very long line: its end is not kept
        }
        if window.elapsed() >= Duration::from_secs(1) {
            window = Instant::now();
            lines = 0;
        }
        lines += 1;
        if lines <= LOG_LINES_PER_SECOND {
            i.logf(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']));
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Reads one line of at most 64 KB, without its end; `None` at the end of the pipe, `Err` when the
/// line is too long.
fn read_line(br: &mut BufReader<impl Read>, buf: &mut Vec<u8>) -> std::io::Result<Option<String>> {
    buf.clear();
    let n = br.by_ref().take(LINE_MAX as u64 + 1).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.last() != Some(&b'\n') {
        if n > LINE_MAX {
            return Err(std::io::Error::other("a line too long"));
        }
        return Ok(None); // the pipe ended in the middle of a line
    }
    buf.pop();
    match std::str::from_utf8(buf) {
        Ok(s) => Ok(Some(s.to_string())),
        Err(_) => Err(std::io::Error::other("a line that is no text")),
    }
}

/// Handles everything the runtime sends. It is the trust boundary on this side: a disc controls what
/// comes down this pipe, so sizes are checked before anything is read, every message is one [`said::event`] knows, and
/// anything else ends the process.
fn read_pipe(i: &Arc<Inner>, r: impl Read) {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_loop(i, r)));
    if !i.ended.load(Ordering::SeqCst) {
        i.turned_out.store(true, Ordering::SeqCst); // it left, or said something it shouldn't, before it was asked to go
    }
    if res.is_err() {
        // What comes down this pipe is a disc's to choose: a bug it finds here ends this process,
        // not the host.
        i.logf("crashed reading from the runtime");
    }
    i.end();
    // The process may still be going down: `done` is set by whoever sees it gone, but nothing more
    // will be read, so the readers of the picture are woken now.
    i.notify();
    if let Some(f) = &i.o.on_event {
        f(Event { kind: "exit".into(), args: Vec::new() });
    }
}

fn read_loop(i: &Arc<Inner>, r: impl Read) {
    let mut br = BufReader::with_capacity(1 << 16, r);
    let mut buf = Vec::new();
    let mut row: Vec<u8> = Vec::new();
    let mut window = Instant::now();
    let mut lines = 0usize;
    let mut ready = false;
    let roomed = i.o.way.is_some();
    let (mut second, mut printed) = (Instant::now(), 0usize);
    loop {
        let line = match read_line(&mut br, &mut buf) {
            Ok(Some(l)) => l,
            Ok(None) => return,
            Err(e) => {
                i.logf(&format!("could not read from the runtime: {e}"));
                return;
            }
        };
        lines += 1;
        if lines > LINES_PER_WINDOW {
            if let Some(wait) = LINK_WINDOW.checked_sub(window.elapsed()) {
                std::thread::sleep(wait);
            }
            window = Instant::now();
            lines = 0;
        }
        let w: Vec<&str> = line.split(' ').collect();
        // Its first word is that it's ready, said once; a log line may come before.
        let early = w[0] == "log" || (roomed && w[0] == "usage");
        if !early && (w[0] == "ready") == ready {
            i.logf("the runtime said something out of turn: it was ended");
            return;
        }
        match w[0] {
            // Java in a room says what it uses, before its first word: this program can't look.
            "usage" if roomed => {
                let Some(u) = room::said_usage(&w[1..]) else {
                    i.logf("the runtime sent something that is no message: it was ended");
                    return;
                };
                i.lock().uses = Some((Instant::now(), u));
            }
            "ready" if w.len() == 1 => {
                if roomed && room::SAYS_USAGE && i.lock().uses.is_none() {
                    i.logf("the runtime didn't say what it uses: it was ended");
                    return;
                }
                ready = true;
                i.lock().ready = true;
                i.notify();
            }
            "log" => {
                // In a room this is all it prints on; the platform holds a disc's printing back to the same pace.
                if roomed {
                    if second.elapsed() >= Duration::from_secs(1) {
                        (second, printed) = (Instant::now(), 0);
                    }
                    printed += 1;
                    if printed > LOG_LINES_PER_SECOND * 2 {
                        continue;
                    }
                }
                let said: String = line.strip_prefix("log ").unwrap_or("").chars().take(LOG_LINE_MAX).collect();
                i.logf(&said);
            }
            "frame" => {
                if w.len() != 5 {
                    i.logf("bad frame message");
                    return;
                }
                let n = |s: &str| s.parse::<i64>().ok().filter(|n| (0..=WIDTH as i64).contains(n)).unwrap_or(-1);
                let (x, y, fw, fh) = (n(w[1]), n(w[2]), n(w[3]), n(w[4]));
                if x < 0 || y < 0 || fw <= 0 || fh <= 0 || x + fw > WIDTH as i64 || y + fh > HEIGHT as i64 {
                    i.logf("bad frame size");
                    return;
                }
                let (x, y, fw, fh) = (x as usize, y as usize, fw as usize, fh as usize);
                // A picture counts for as many lines as its size makes it.
                lines += fw * fh / (WIDTH * HEIGHT * PLANES_PER_WINDOW / LINES_PER_WINDOW);
                row.resize(fw * 4, 0);
                for j in 0..fh {
                    if br.read_exact(&mut row).is_err() {
                        return;
                    }
                    let mut g = i.lock();
                    let o = ((y + j) * WIDTH + x) * 4;
                    let px = &mut g.frame[o..o + fw * 4];
                    for (d, s) in px.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                        // ARGB to RGBA, not premultiplied in either
                        d.copy_from_slice(&[s[1], s[2], s[3], s[0]]);
                    }
                }
            }
            "flush" if w.len() == 1 => {
                let v = {
                    let mut g = i.lock();
                    g.version += 1;
                    g.changes += 1;
                    g.version
                };
                i.notify();
                if let Some(f) = &i.o.on_frame {
                    f(v);
                }
            }
            kind => {
                let Some(e) = said::event(kind, &w[1..]) else {
                    i.logf("the runtime sent something that is no message: it was ended");
                    return;
                };
                if let Some(f) = &i.o.on_event {
                    f(e);
                }
            }
        }
    }
}

/// Ends the process when it passes a limit, or, in a room, no longer says what it uses.
fn watch(i: &Arc<Inner>, pid: u32, l: Limits, stop: Receiver<()>) {
    if l.every.is_zero() {
        return;
    }
    let mut w = Watch::default();
    let every = l.every;
    loop {
        match stop.recv_timeout(every) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => return,
        }
        let u = match &i.o.way {
            // Without a number (a starter's Java) the starter watches it.
            None => (pid != 0).then(|| limits::usage(pid)).flatten(),
            Some(_) => i.lock().uses.map(|(_, u)| u),
        };
        let silent = i.o.way.is_some() && room::SAYS_USAGE && i.lock().uses.is_none_or(|(at, _)| at.elapsed() > room::USAGE_WITHIN);
        // Its own file classes keep to less than this; what it wrote is counted from here too.
        let full = l.disk > 0 && keep::over(&[i.o.work_dir.join(OWN)], l.disk);
        let why = u.and_then(|u| w.check(&l, Instant::now(), u));
        let why = why.or_else(|| full.then(|| "it filled its storage".to_string()));
        let why = why.or_else(|| silent.then(|| "it no longer says what it uses".to_string()));
        if let Some(why) = why {
            i.turned_out.store(true, Ordering::SeqCst);
            i.logf(&format!("ending the disc's Java process: {why}"));
            if let Some(f) = &i.o.on_event {
                f(Event { kind: "limit".into(), args: vec![why] });
            }
            i.closed.store(true, Ordering::SeqCst);
            i.end();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is heard of a process that says this: its events, its log, and the pictures shown.
    fn heard(said: &[u8]) -> (Vec<Event>, Vec<String>, i64) {
        heard_by(said, None)
    }

    fn heard_by(said: &[u8], way: Option<room::Way>) -> (Vec<Event>, Vec<String>, i64) {
        let (events, logs) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let nowhere = PathBuf::new;
        let java = Java { path: nowhere(), version: String::new() };
        let mut o = Options::new(java, nowhere(), nowhere(), nowhere());
        o.way = way;
        let (e, l) = (events.clone(), logs.clone());
        o.on_event = Some(Box::new(move |x| e.lock().unwrap().push(x)));
        o.log = Some(Box::new(move |x| l.lock().unwrap().push(x.to_string())));
        let i = Arc::new(Inner {
            o,
            tx: sync_channel(1).0,
            sh: Mutex::new(Shared { frame: vec![0; WIDTH * HEIGHT * 4], ..Shared::default() }),
            cv: Condvar::new(),
            closed: AtomicBool::new(false),
            turned_out: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            kill: Mutex::new(None),
            watch_stop: Mutex::new(None),
        });
        read_loop(&i, said);
        let v = i.lock().version;
        (std::mem::take(&mut events.lock().unwrap()), std::mem::take(&mut logs.lock().unwrap()), v)
    }

    /// Anything that is no message ends the session: what follows it is never heard.
    #[test]
    fn what_is_no_message_ends_it() {
        let (e, l, v) = heard(b"log early\nready\nplay 1 -1 -1 0.0\nframe 0 0 1 1\n\xff\x01\x02\x03flush\nstop\n");
        assert_eq!((e.len(), l.len(), v), (2, 1, 1), "{e:?} {l:?}");
        for bad in [
            "open /etc/passwd",
            "limit x",
            "exit",
            "",
            " ",
            "ready",
            "ready 1",
            "play 1",
            "play 1 -1 -1 NaN",
            "gpr 1 x",
            "appfailed 1 <b>words</b>",
            "frame 0 0 0 1",
            "frame -1 0 1 1",
            "frame 1919 0 2 1",
            "frame 0 0 99999999999999999999 1",
            "frame 0 0 1",
            "flush 1",
            "STOP",
            "stop\r",
            "pointer http://192.0.2.1/",
        ] {
            let (e, l, v) = heard(format!("ready\n{bad}\nstop\nflush\n").as_bytes());
            assert!(e.is_empty() && v == 0 && l.len() == 1, "{bad:?}: {e:?} {l:?}");
        }
        // Nothing before it is ready but its log; and no line without an end.
        assert!(heard(b"stop\nready\nstop\n").0.is_empty());
        let mut long = b"ready\nlog ".to_vec();
        long.resize(LINE_MAX * 4, b'x');
        long.extend(b"\nstop\n");
        assert!(heard(&long).0.is_empty());
        assert!(heard(b"ready\n\xff\xfe\nstop\n").0.is_empty());
    }

    /// What it uses is said in a room and nowhere else, and comes before its first word where the platform can say it.
    #[test]
    fn what_a_room_uses_is_said_first() {
        #[derive(Debug)]
        struct None_;
        impl super::super::RoomHost for None_ {
            fn support(&self) -> std::result::Result<(), String> {
                Err("no rooms".into())
            }
            fn open(&self, _: &super::super::RoomAsk) -> std::io::Result<super::super::RoomOpened> {
                Err(std::io::Error::other("no rooms"))
            }
            fn over(&self, _: &str) -> Option<super::super::RoomOver> {
                None
            }
            fn stop(&self, _: &str) -> std::io::Result<bool> {
                Ok(false)
            }
        }
        let way = || Some(room::Way { host: Arc::new(None_), data: PathBuf::new() });
        assert_eq!(heard_by(b"usage 1000 10 5\nready\nstop\nusage 1000 20 5\nstop\n", way()).0.len(), 2);
        assert_eq!(heard_by(b"ready\nstop\n", way()).0.len(), usize::from(!room::SAYS_USAGE));
        for bad in ["usage", "usage 1 2", "usage 1 2 x", "usage -1 2 3", "usage 0 0 0"] {
            let (e, l, _) = heard_by(format!("usage 1000 10 5\nready\n{bad}\nstop\n").as_bytes(), way());
            assert!(e.is_empty() && l.len() == 1, "{bad}: {e:?} {l:?}");
        }
        assert!(heard(b"ready\nusage 1000 10 5\nstop\n").0.is_empty());
        // Printing in a flood costs only the printing.
        let mut flood = b"usage 1000 10 5\nready\n".to_vec();
        flood.extend(b"log x\n".repeat(400));
        flood.extend(b"stop\n");
        let (e, l, _) = heard_by(&flood, way());
        assert!(e.len() == 1 && l.len() < 400, "{}", l.len());
    }
}
