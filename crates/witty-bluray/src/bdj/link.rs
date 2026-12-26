// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Java in a process of its own. A disc's applications are the disc's code, so the process that runs
//! them is not the one that holds the sessions: if Java misbehaves, or the process running it dies, the
//! session hears that its Java ended and the disc plays on from its playlists.
//!
//! The session's side is [`RemoteJava`], a [`JavaLauncher`]. It reads the disc's program files into
//! the shared data folder ([`export_program`]) and opens a link to the other process, which answers
//! with [`serve_link`]: that runs Java on those files through a [`Host`], with every limit and the
//! confinement a [`Host`] has. The link is whatever the caller gives ([`LinkOpener`]): in the module it
//! is a socket the host relays between its two processes; in tests a pair of channels.
//!
//! What goes over it, one message each:
//!
//! - to Java's side, text: `line <a line for the runtime>`, `png` (send the picture), `close`;
//! - back, JSON text with `t`: `ready`, `failed {error}`, `event {kind, args}`, `frame {v}`,
//!   `log {line}`, `exit {error, stopped}`, `png {v, parts}` followed by that many binary messages
//!   holding the PNG, and `probe {version, path, cantRun}` for a link opened only to try Java.
//!
//! The link's query says which session: `session` (the folder's name under `bdj/sessions`), or
//! `probe=1`. Which Java runs is Java's side's to say, never the link's.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::said;
use super::{Event, Host, JavaProbe, Limits, LocalJava, Options, RoomHost, export_program, sync_lines, title_lines};
use crate::open::Disc;
use crate::session::{JavaHost, JavaLauncher, JavaSink};
use crate::vm::Registers;

/// One message of the link, as the side that reads it gets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkMsg {
    /// A text message.
    Text(String),
    /// A binary message.
    Binary(Vec<u8>),
    /// The link closed (the last message): why, when it wasn't asked to.
    Closed(Option<String>),
}

/// The sending half of a link. Sending on a closed link does nothing.
pub trait LinkOut: Send + Sync {
    /// Sends a text message.
    fn text(&self, s: String);
    /// Sends a binary message.
    fn binary(&self, b: Vec<u8>);
    /// Closes the link, after what was sent.
    fn close(&self);
}

/// Opens a link to the process that runs Java.
pub trait LinkOpener: Send + Sync {
    /// Opens it with this query. `inbox` hears every message from the other side, from any thread,
    /// in order; the last is [`LinkMsg::Closed`].
    fn open(&self, query: Vec<(String, String)>, inbox: Box<dyn Fn(LinkMsg) + Send + Sync>) -> Result<Arc<dyn LinkOut>, String>;
}

/// The most one binary message of a picture holds: the host's sockets carry 1 MB.
const PART: usize = 512 << 10;
/// The most parts a picture has: its points as they are, and a little for the rest of the file.
const PARTS: usize = super::WIDTH * super::HEIGHT * 4 / PART + 2;
/// The longest text message, and the longest words in one.
const TEXT_MAX: usize = 32 << 10;
const WORDS_MAX: usize = 200;
/// The most text messages a tenth of a second: what [`Host`] lets through, and room for its own.
const TEXTS_PER_WINDOW: usize = 1000;
const WINDOW: Duration = Duration::from_millis(100);
/// How long Java may take to start before the disc plays without it.
const READY_WITHIN: Duration = Duration::from_secs(60);
/// How long a picture may take to come.
const PNG_WITHIN: Duration = Duration::from_secs(3);

/// A probe's answer, once it comes.
type Said = (Mutex<Option<Result<JavaProbe, String>>>, Condvar);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What comes back over the link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", deny_unknown_fields)]
enum Back {
    Ready,
    Failed { error: String },
    Event { kind: String, args: Vec<String> },
    Frame { v: i64 },
    Log { line: String },
    Exit { error: Option<String>, stopped: bool },
    Png { v: i64, parts: usize },
    Probe(JavaProbe),
}

fn json(b: &Back) -> String {
    serde_json::to_string(b).unwrap_or_default()
}

/// A session's folder name under `bdj/sessions`.
pub(crate) fn session_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) && s != "." && s != ".."
}

/// A name for one start of a session's Java, or `None` when the session's own is unusable. A session may start Java
/// again while the folder of the one before is still being cleared: each start has its own.
pub(crate) fn one_start(session: &str) -> Option<String> {
    static STARTS: AtomicU64 = AtomicU64::new(0);
    let name = format!("{session}.{}", STARTS.fetch_add(1, Ordering::Relaxed));
    (!session.is_empty() && session_ok(&name)).then_some(name)
}

fn sessions(data_dir: &Path) -> PathBuf {
    data_dir.join("bdj").join("sessions")
}

// ------------------------------------------------------------------------------------------------
// The session's side

/// Starts a disc's applications in another process, over links a [`LinkOpener`] makes. The disc's
/// program files go in `data_dir`, which the other process must share.
#[derive(Clone)]
pub struct RemoteJava {
    /// The folder both processes write in.
    pub data_dir: PathBuf,
    /// How the link is made.
    pub link: Arc<dyn LinkOpener>,
    /// How long Java may take to start.
    pub ready_within: Duration,
}

impl RemoteJava {
    /// The other process's Java, with its files under `data_dir`.
    pub fn new(data_dir: impl Into<PathBuf>, link: Arc<dyn LinkOpener>) -> Self {
        RemoteJava { data_dir: data_dir.into(), link, ready_within: READY_WITHIN }
    }

    /// Asks the other process whether its Java can run a disc's programs (see [`LocalJava::probe`]).
    /// An error is that no Java was found, or the link failed.
    pub fn probe(&self) -> Result<JavaProbe, String> {
        let said: Arc<Said> = Arc::new((Mutex::new(None), Condvar::new()));
        let s = said.clone();
        let inbox = move |m: LinkMsg| {
            let answer = match m {
                LinkMsg::Text(t) if t.len() > TEXT_MAX => Err("the Java process sent something unreadable".to_string()),
                LinkMsg::Text(t) => match serde_json::from_str::<Back>(&t) {
                    Ok(Back::Probe(p)) if p.version.is_empty() || said::version(&p.version).is_some() => {
                        Ok(JavaProbe { cant_run: said::words(&p.cant_run, WORDS_MAX), ..p })
                    }
                    Ok(Back::Failed { error }) => Err(said::words(&error, WORDS_MAX)),
                    _ => Err("the Java process sent something unreadable".to_string()),
                },
                LinkMsg::Closed(why) => Err(why.unwrap_or_else(|| "the Java process said nothing".to_string())),
                LinkMsg::Binary(_) => Err("the Java process sent something unreadable".to_string()),
            };
            let mut g = lock(&s.0);
            if g.is_none() {
                *g = Some(answer);
                s.1.notify_all();
            }
        };
        let q = vec![("probe".to_string(), "1".to_string())];
        let out = self.link.open(q, Box::new(inbox))?;
        let end = Instant::now() + self.ready_within;
        let mut g = lock(&said.0);
        while g.is_none() {
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            g = said.1.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let answer = g.take().unwrap_or_else(|| Err("the Java process didn't answer".to_string()));
        drop(g);
        out.close();
        answer
    }
}

/// What one remote Java's messages change.
struct Remote {
    sink: Arc<dyn JavaSink>,
    work: PathBuf,
    version: AtomicI64,
    /// Started: `None` while starting; then whether it did.
    ready: Mutex<Option<Result<(), String>>>,
    ready_cv: Condvar,
    /// The last picture and its number, and the picture coming in parts.
    png: Mutex<PngState>,
    png_cv: Condvar,
    pngs: AtomicU64,
    /// The sink heard how it ended.
    ended: AtomicBool,
    /// The sink heard the `exit` event, the last of a process.
    saw_exit: AtomicBool,
    /// The session closed it.
    closing: AtomicBool,
    /// Pictures asked for that haven't begun to come.
    asked: AtomicU64,
    /// It sent something that is no message: nothing more of it is heard.
    bad: AtomicBool,
    /// This tenth of a second, and the text messages in it.
    pace: Mutex<(Instant, usize)>,
    /// Closes the link when it has to be from this side.
    out: OnceLock<Arc<dyn LinkOut>>,
}

#[derive(Default)]
struct PngState {
    last: Option<(Vec<u8>, i64)>,
    coming: Option<(i64, usize, Vec<u8>)>,
}

impl Remote {
    fn set_ready(&self, r: Result<(), String>) -> bool {
        let mut g = lock(&self.ready);
        if g.is_some() {
            return false;
        }
        *g = Some(r);
        self.ready_cv.notify_all();
        true
    }

    fn started(&self) -> bool {
        matches!(*lock(&self.ready), Some(Ok(())))
    }

    /// Tells the sink once how Java ended.
    fn exit(&self, error: Option<String>, stopped: bool) {
        if !self.started() {
            let _ = self.set_ready(Err(error.unwrap_or_else(|| "Java ended before it was ready".to_string())));
            return;
        }
        if !self.ended.swap(true, Ordering::SeqCst) {
            // A process that died sent no `exit` event: the session hears one all the same.
            if !self.saw_exit.swap(true, Ordering::SeqCst) {
                self.sink.event(Event { kind: "exit".into(), args: Vec::new() });
            }
            self.sink.exit(error, stopped);
        }
        self.png_cv.notify_all();
    }

    /// What comes from the process that holds the disc's Java. Each message is one there is, within its size and
    /// number; anything else ends that process, and the disc plays on without it.
    fn hear(&self, m: LinkMsg) {
        if self.bad.load(Ordering::SeqCst) && !matches!(m, LinkMsg::Closed(_)) {
            return;
        }
        let good = match m {
            LinkMsg::Text(t) => {
                self.pace();
                t.len() <= TEXT_MAX && serde_json::from_str(&t).is_ok_and(|b| self.take(b))
            }
            LinkMsg::Binary(b) => self.picture(b),
            LinkMsg::Closed(why) => {
                self.gone(why);
                true
            }
        };
        if !good && !self.bad.swap(true, Ordering::SeqCst) {
            self.sink.log("the Java process sent something that is no message: it was ended");
            self.exit(Some("it sent something it shouldn't".to_string()), false);
            if let Some(o) = self.out.get() {
                o.text("close".to_string());
                o.close();
            }
        }
    }

    /// Holds a flood back, as the pipe from Java does.
    fn pace(&self) {
        let mut g = lock(&self.pace);
        g.1 += 1;
        if g.1 > TEXTS_PER_WINDOW {
            if let Some(wait) = WINDOW.checked_sub(g.0.elapsed()) {
                std::thread::sleep(wait);
            }
            *g = (Instant::now(), 0);
        }
    }

    /// Whether the message may be, and what it does.
    fn take(&self, b: Back) -> bool {
        match b {
            Back::Ready => self.set_ready(Ok(())),
            Back::Failed { error } => self.set_ready(Err(said::words(&error, WORDS_MAX))),
            Back::Log { line } => {
                self.sink.log(&line.chars().take(4096).collect::<String>());
                true
            }
            Back::Exit { error, stopped } => {
                self.exit(error.map(|e| said::words(&e, WORDS_MAX)), stopped || self.closing.load(Ordering::SeqCst));
                true
            }
            Back::Event { kind, args } => {
                let e = match (kind.as_str(), args.as_slice()) {
                    ("exit", []) => Event { kind, args },
                    ("limit", [why]) => Event { args: vec![said::words(why, WORDS_MAX)], kind },
                    _ => match said::event(&kind, &args) {
                        Some(e) => e,
                        None => return false,
                    },
                };
                if e.kind != "exit" || !self.saw_exit.swap(true, Ordering::SeqCst) {
                    self.sink.event(e);
                }
                true
            }
            Back::Frame { v } if v >= 0 => {
                self.version.store(v, Ordering::SeqCst);
                self.sink.frame(v);
                true
            }
            Back::Png { v, parts } if v >= 0 && parts <= PARTS => {
                // Only when asked, and one at a time.
                if self.asked.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_err() {
                    return false;
                }
                let mut g = lock(&self.png);
                if g.coming.is_some() {
                    return false;
                }
                if parts == 0 {
                    g.last = Some((Vec::new(), v));
                    self.pngs.fetch_add(1, Ordering::SeqCst);
                    self.png_cv.notify_all();
                } else {
                    g.coming = Some((v, parts, Vec::new()));
                }
                true
            }
            Back::Frame { .. } | Back::Png { .. } | Back::Probe(_) => false,
        }
    }

    /// One part of a picture that was announced.
    fn picture(&self, b: Vec<u8>) -> bool {
        let mut g = lock(&self.png);
        let Some((v, left, mut buf)) = g.coming.take() else { return false };
        buf.extend(&b);
        if b.is_empty() || b.len() > PART || !buf.starts_with(b"\x89PNG\r\n\x1a\n") {
            return false;
        }
        if left > 1 {
            g.coming = Some((v, left - 1, buf));
        } else {
            g.last = Some((buf, v));
            self.pngs.fetch_add(1, Ordering::SeqCst);
            self.png_cv.notify_all();
        }
        true
    }

    /// The link closed.
    fn gone(&self, why: Option<String>) {
        let stopped = self.closing.load(Ordering::SeqCst);
        let error = if stopped { None } else { Some(why.unwrap_or_else(|| "the Java process ended without a word".to_string())) };
        self.exit(error, stopped);
        // The other side removes the session's folder as Java ends; when that process died
        // first, nobody else will.
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

impl JavaLauncher for RemoteJava {
    fn start(&self, disc: &Arc<Disc>, session: &str, sink: Arc<dyn JavaSink>) -> Result<Arc<dyn JavaHost>, String> {
        let session = &one_start(session).ok_or("the session's name is unusable")?;
        if self.data_dir.as_os_str().is_empty() {
            return Err("no folder to write to was given, so a disc's Java programs can't run".to_string());
        }
        let work = sessions(&self.data_dir).join(session);
        let _ = std::fs::remove_dir_all(&work);
        if let Err(e) = export_program(disc, &work) {
            let _ = std::fs::remove_dir_all(&work);
            return Err(e.to_string());
        }
        let st = Arc::new(Remote {
            sink,
            work: work.clone(),
            version: AtomicI64::new(0),
            ready: Mutex::new(None),
            ready_cv: Condvar::new(),
            png: Mutex::new(PngState::default()),
            png_cv: Condvar::new(),
            pngs: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            saw_exit: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            asked: AtomicU64::new(0),
            bad: AtomicBool::new(false),
            pace: Mutex::new((Instant::now(), 0)),
            out: OnceLock::new(),
        });
        let q = vec![("session".to_string(), session.to_string())];
        let hears = st.clone();
        let out = match self.link.open(q, Box::new(move |m| hears.hear(m))) {
            Ok(o) => o,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&work);
                return Err(e);
            }
        };
        let _ = st.out.set(out.clone());
        let end = Instant::now() + self.ready_within;
        let mut g = lock(&st.ready);
        while g.is_none() {
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            g = st.ready_cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let r = g.take().unwrap_or_else(|| Err("Java took too long to start".to_string()));
        *g = Some(r.clone());
        drop(g);
        if let Err(e) = r {
            st.closing.store(true, Ordering::SeqCst);
            out.close();
            let _ = std::fs::remove_dir_all(&work);
            return Err(e);
        }
        Ok(Arc::new(RemoteHost { out, st }))
    }
}

struct RemoteHost {
    out: Arc<dyn LinkOut>,
    st: Arc<Remote>,
}

impl Drop for RemoteHost {
    fn drop(&mut self) {
        self.close();
    }
}

impl RemoteHost {
    fn line(&self, l: &str) {
        self.out.text(format!("line {l}"));
    }
}

impl JavaHost for RemoteHost {
    fn sync(&self, r: &Registers) {
        for l in sync_lines(r) {
            self.line(&l);
        }
    }
    fn start_title(&self, title: i64, o: &crate::BDJObject) {
        for l in title_lines(title, o) {
            self.line(&l);
        }
    }
    fn send(&self, line: &str) {
        if !line.contains(['\r', '\n']) {
            self.line(line);
        }
    }
    fn png(&self) -> (Vec<u8>, i64) {
        let now = self.st.version.load(Ordering::SeqCst);
        {
            let g = lock(&self.st.png);
            if let Some((b, v)) = &g.last
                && (*v == now || self.st.ended.load(Ordering::SeqCst))
            {
                return (b.clone(), *v);
            }
        }
        if self.st.ended.load(Ordering::SeqCst) {
            return (Vec::new(), now);
        }
        let before = self.st.pngs.load(Ordering::SeqCst);
        self.st.asked.fetch_add(1, Ordering::SeqCst);
        self.out.text("png".to_string());
        let end = Instant::now() + PNG_WITHIN;
        let mut g = lock(&self.st.png);
        while self.st.pngs.load(Ordering::SeqCst) == before && !self.st.ended.load(Ordering::SeqCst) {
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            g = self.st.png_cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        g.last.clone().unwrap_or((Vec::new(), now))
    }
    fn version(&self) -> i64 {
        self.st.version.load(Ordering::SeqCst)
    }
    fn close(&self) {
        if !self.st.closing.swap(true, Ordering::SeqCst) {
            self.out.text("close".to_string());
            self.out.close();
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Java's side

/// Java's side of one link: what [`serve_link`] started, until it ends.
pub struct LinkServer {
    host: Option<Host>,
    out: Arc<dyn LinkOut>,
}

/// Answers a link from a session's process (see the module's documentation above). `data_dir` is the
/// folder both processes share; the Java is the one that comes with this program; `limits` holds Java to [`Limits::default`] when `None`. A link opened
/// only to try Java is answered and closed here.
pub fn serve_link(data_dir: &Path, limits: Option<Limits>, query: &[(String, String)], out: Arc<dyn LinkOut>) -> LinkServer {
    let mut l = LocalJava::at(data_dir);
    l.limits = limits;
    serve(l, query, out)
}

/// [`serve_link`] for a program that has its server start Java in a room: Java is started so and in no other way.
pub fn serve_link_in_rooms(
    data_dir: &Path,
    rooms: Arc<dyn RoomHost>,
    limits: Option<Limits>,
    query: &[(String, String)],
    out: Arc<dyn LinkOut>,
) -> LinkServer {
    let mut l = LocalJava::at(data_dir);
    l.limits = limits;
    match l.in_rooms(rooms) {
        Ok(l) => serve(l, query, out),
        Err(_) => failed("the Java process has no folder to write to".to_string(), out),
    }
}

fn failed(error: String, out: Arc<dyn LinkOut>) -> LinkServer {
    out.text(json(&Back::Failed { error }));
    out.close();
    LinkServer { host: None, out }
}

/// [`serve_link`] with the Java and folder a test names.
pub(crate) fn serve(l: LocalJava, query: &[(String, String)], out: Arc<dyn LinkOut>) -> LinkServer {
    let data_dir = l.data_dir.as_path();
    let q = |k: &str| query.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v.as_str());
    let fail = |error: String| failed(error, out.clone());
    if data_dir.as_os_str().is_empty() {
        return fail("the Java process has no folder to write to".to_string());
    }
    if q("probe") == "1" {
        return match l.probe() {
            Ok(p) => {
                out.text(json(&Back::Probe(p)));
                out.close();
                LinkServer { host: None, out: out.clone() }
            }
            Err(e) => fail(e.to_string()),
        };
    }
    let session = q("session");
    if !session_ok(session) {
        return fail("the link names no usable session".to_string());
    }
    let java = match l.java() {
        Ok(j) => j,
        Err(e) => return fail(e.to_string()),
    };
    let root = data_dir.join("bdj");
    let mut o = Options::new(java, root.clone(), sessions(data_dir).join(session), root.join("kept"));
    o.limits = l.limits;
    o.way = l.way();
    #[cfg(feature = "trial")]
    let note = trial::Notes::new(&root);
    let to = out.clone();
    #[cfg(feature = "trial")]
    let n = note.clone();
    o.on_event = Some(Box::new(move |e: Event| {
        #[cfg(feature = "trial")]
        n.add(&format!("event {} {}", e.kind, e.args.join(" ")));
        to.text(json(&Back::Event { kind: e.kind, args: e.args }));
    }));
    let to = out.clone();
    o.on_frame = Some(Box::new(move |v| to.text(json(&Back::Frame { v }))));
    let to = out.clone();
    o.log = Some(Box::new(move |l: &str| {
        #[cfg(feature = "trial")]
        note.add(&format!("log {l}"));
        to.text(json(&Back::Log { line: l.to_string() }));
    }));
    let to = out.clone();
    #[cfg(feature = "trial")]
    let n = trial::Notes::new(&root);
    o.on_exit = Some(Box::new(move |error, stopped| {
        #[cfg(feature = "trial")]
        n.add(&format!("exit {}", error.as_deref().unwrap_or("well")));
        to.text(json(&Back::Exit { error, stopped }));
        to.close();
    }));
    match Host::start_exported(o) {
        Ok(h) => {
            out.text(json(&Back::Ready));
            LinkServer { host: Some(h), out }
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(sessions(data_dir).join(session));
            fail(e.to_string())
        }
    }
}

/// For the run that proves a system: what the disc's Java said, in a file the run reads (`bdj/trial.txt`).
#[cfg(feature = "trial")]
mod trial {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    pub(super) struct Notes(Arc<Mutex<Option<std::fs::File>>>);

    impl Notes {
        pub(super) fn new(root: &std::path::Path) -> Notes {
            Notes(Arc::new(Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(root.join("trial.txt")).ok())))
        }

        pub(super) fn add(&self, line: &str) {
            if let Some(f) = super::lock(&self.0).as_mut() {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}

impl LinkServer {
    /// Whether there is nothing more to do: the link was answered, or Java ended.
    pub fn done(&self) -> bool {
        self.host.as_ref().is_none_or(Host::is_done)
    }

    /// Handles one message from the session's side.
    pub fn hear(&self, m: LinkMsg) {
        let Some(h) = &self.host else { return };
        match m {
            LinkMsg::Text(t) => {
                if let Some(line) = t.strip_prefix("line ") {
                    if !line.contains(['\r', '\n']) {
                        h.send(line);
                    }
                } else if t == "png" {
                    let (b, v) = h.png();
                    let parts: Vec<&[u8]> = b.chunks(PART).collect();
                    self.out.text(json(&Back::Png { v, parts: parts.len() }));
                    for p in parts {
                        self.out.binary(p.to_vec());
                    }
                } else if t == "close" {
                    h.close();
                }
            }
            LinkMsg::Binary(_) => {}
            // The session's process went, or closed the link: Java ends with it.
            LinkMsg::Closed(_) => h.close(),
        }
    }
}

impl Drop for LinkServer {
    fn drop(&mut self) {
        if let Some(h) = &self.host {
            h.close();
        }
    }
}
