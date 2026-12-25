// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Java in a process of its own (BLU-043, BIM-224), over a link of two channels in place of the
//! host's socket: `RemoteJava` on the session's side, `serve_link` on Java's. The link can be cut the
//! way a process that dies cuts it, and the session goes on.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use witty_disc_session::{Action, Prefs, Session, Start};

use super::bdj::{bdjo, disc_with, java_for_test, wait_for};
use crate::bdj::link::serve;
use crate::bdj::{LinkMsg, LinkOpener, LinkOut, LocalJava, RemoteJava};
use crate::session::open_session_with;
use crate::synth::TempDir;

type Inbox = Arc<dyn Fn(LinkMsg) + Send + Sync>;

/// Java's side's sending half: straight into the session's inbox.
struct ToSession {
    inbox: Inbox,
    closed: AtomicBool,
}

impl LinkOut for ToSession {
    fn text(&self, s: String) {
        if !self.closed.load(Ordering::SeqCst) {
            (self.inbox)(LinkMsg::Text(s));
        }
    }
    fn binary(&self, b: Vec<u8>) {
        if !self.closed.load(Ordering::SeqCst) {
            (self.inbox)(LinkMsg::Binary(b));
        }
    }
    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            (self.inbox)(LinkMsg::Closed(None));
        }
    }
}

/// The session's sending half: to the thread that is Java's side.
struct ToJava(Mutex<Option<Sender<LinkMsg>>>);

impl LinkOut for ToJava {
    fn text(&self, s: String) {
        if let Some(tx) = &*self.0.lock().unwrap() {
            let _ = tx.send(LinkMsg::Text(s));
        }
    }
    fn binary(&self, b: Vec<u8>) {
        if let Some(tx) = &*self.0.lock().unwrap() {
            let _ = tx.send(LinkMsg::Binary(b));
        }
    }
    fn close(&self) {
        if let Some(tx) = self.0.lock().unwrap().take() {
            let _ = tx.send(LinkMsg::Closed(None));
        }
    }
}

/// Links whose other end runs in this process, on a thread of its own, as the Java process would.
/// `die` ends the other side as a crash does: no word, the link cut, Java gone.
struct Pair {
    data: std::path::PathBuf,
    java: String,
    sides: Mutex<Vec<(Arc<ToSession>, Sender<LinkMsg>)>>,
}

impl Pair {
    fn new(data: &std::path::Path, java: &str) -> Arc<Self> {
        Arc::new(Pair { data: data.to_path_buf(), java: java.to_string(), sides: Mutex::new(Vec::new()) })
    }

    fn die(&self) {
        for (to, tx) in self.sides.lock().unwrap().drain(..) {
            to.closed.store(true, Ordering::SeqCst);
            (to.inbox)(LinkMsg::Closed(Some("the process ended".into())));
            let _ = tx.send(LinkMsg::Text("die".into()));
        }
    }
}

impl LinkOpener for Pair {
    fn open(&self, query: Vec<(String, String)>, inbox: Box<dyn Fn(LinkMsg) + Send + Sync>) -> Result<Arc<dyn LinkOut>, String> {
        let to = Arc::new(ToSession { inbox: Arc::from(inbox), closed: AtomicBool::new(false) });
        let (tx, rx) = channel::<LinkMsg>();
        self.sides.lock().unwrap().push((to.clone(), tx.clone()));
        let (data, java) = (self.data.clone(), self.java.clone());
        std::thread::spawn(move || {
            let server = serve(LocalJava::at(&data).with_java(&java), &query, to);
            while let Ok(m) = rx.recv() {
                if m == LinkMsg::Text("die".into()) {
                    return; // dropping it ends Java at once
                }
                let last = matches!(m, LinkMsg::Closed(_));
                server.hear(m);
                if last {
                    return;
                }
            }
        });
        Ok(Arc::new(ToJava(Mutex::new(Some(tx)))))
    }
}

fn fs_of(dir: &std::path::Path) -> Box<dyn witty_disc_fs::DiscFs> {
    witty_disc_fs::open_path(dir).expect("a disc folder")
}

/// Without Java to try, the other side says so, and nothing is left running.
#[test]
fn a_probe_over_the_link_says_what_java_said() {
    let data = TempDir::new();
    let r = RemoteJava::new(data.path(), Pair::new(data.path(), "/no/such/java"));
    let e = r.probe().expect_err("no Java there");
    assert!(!e.is_empty());
    if let Some(j) = java_for_test() {
        let r = RemoteJava::new(data.path(), Pair::new(data.path(), &j.path.display().to_string()));
        let p = r.probe().expect("an answer");
        assert!(!p.version.is_empty() && p.cant_run.is_empty(), "{p:?}");
    }
}

/// The link can't name a program: a `java` in its query changes nothing.
#[test]
fn a_link_cannot_name_the_java_to_run() {
    struct Heard(Mutex<Vec<String>>);
    impl LinkOut for Heard {
        fn text(&self, s: String) {
            self.0.lock().unwrap().push(s);
        }
        fn binary(&self, _: Vec<u8>) {}
        fn close(&self) {}
    }
    let data = TempDir::new();
    let q = |k: &str, v: &str| (k.to_string(), v.to_string());
    let out = Arc::new(Heard(Mutex::new(Vec::new())));
    let link =
        serve(LocalJava::at(data.path()).with_java("/its/own/java"), &[q("probe", "1"), q("java", "/somebody/elses/java")], out.clone());
    assert!(link.done());
    let said = out.0.lock().unwrap().join(" ");
    assert!(said.contains("/its/own/java") && !said.contains("somebody"), "{said}");
}

/// Java that can't start on the other side is said, the disc plays from its playlists, and the
/// session's program files are gone.
#[test]
fn java_that_cannot_start_over_the_link_is_said() {
    let Some(td) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"])) else { return };
    let data = TempDir::new();
    let r = Arc::new(RemoteJava::new(data.path(), Pair::new(data.path(), "/no/such/java")));
    let mut s = open_session_with(fs_of(td.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(r)).expect("a session");
    let p = s.start(&Start::Disc);
    assert!(p.bdj.is_none(), "{p:?}");
    let notes = s.info().notes;
    assert!(notes.len() == 1 && notes[0].contains("Java"), "{notes:?}");
    // Windows may hold a folder whose files were just closed for a moment before it goes.
    let none_left = || std::fs::read_dir(data.path().join("bdj/sessions")).map(|d| d.count()).unwrap_or(0) == 0;
    assert!(wait_for(Duration::from_secs(10), none_left), "the program files went");
}

/// The whole way with a real Java in the other "process": the title's applications start, their
/// picture comes over the link, a key reaches them, and closing the session ends Java there.
#[test]
fn remote_java_runs_a_title_over_the_link() {
    let Some(j) = java_for_test() else { return };
    let Some(td) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"])) else { return };
    let data = TempDir::new();
    let r = Arc::new(RemoteJava::new(data.path(), Pair::new(data.path(), &j.path.display().to_string())));
    let mut s = open_session_with(fs_of(td.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(r)).expect("a session");
    let p = s.start(&Start::Disc);
    assert!(p.kind == "menu" && p.bdj.is_some(), "{p:?}");
    let poll = s.bdj().unwrap();
    let mut change = 0;
    let mut drawn = false;
    assert!(
        wait_for(Duration::from_secs(30), || {
            let r = poll.poll(change, Duration::from_millis(200));
            change = r.change;
            drawn |= r.frame;
            drawn
        }),
        "no picture came"
    );
    let png = poll.frame().expect("a frame");
    assert_eq!(&png[..4], b"\x89PNG", "the picture came over the link whole");
    s.do_action(Action { kind: "key".into(), key: "enter".into(), ..Action::default() });
    assert!(wait_for(Duration::from_secs(20), || poll.poll(change, Duration::from_millis(200)).frame), "the key did not reach Java");
    s.close().unwrap();
    assert!(poll.poll(0, Duration::from_millis(10)).gone, "the applications ended with the session");
    assert!(
        wait_for(Duration::from_secs(10), || std::fs::read_dir(data.path().join("bdj/sessions")).map(|d| d.count()).unwrap_or(0) == 0),
        "the session's files went with Java"
    );
}

/// The process running Java dies: the session hears that its Java ended, plays the disc on from its
/// playlists, and answers as before.
#[test]
fn the_session_goes_on_when_the_java_process_dies() {
    let Some(j) = java_for_test() else { return };
    let Some(td) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"])) else { return };
    let data = TempDir::new();
    let pair = Pair::new(data.path(), &j.path.display().to_string());
    let r = Arc::new(RemoteJava::new(data.path(), pair.clone()));
    let mut s = open_session_with(fs_of(td.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(r)).expect("a session");
    let p = s.start(&Start::Disc);
    assert!(p.bdj.is_some(), "{p:?}");
    let poll = s.bdj().unwrap();
    assert!(wait_for(Duration::from_secs(30), || poll.poll(0, Duration::from_millis(200)).frame), "Java didn't draw");
    pair.die();
    assert!(wait_for(Duration::from_secs(10), || poll.poll(0, Duration::from_millis(50)).gone), "the session didn't hear");
    // The session answers: what it shows now, an action, the disc's titles.
    let now = s.current();
    assert!(now.bdj.is_none() && now.reason.contains("stopped unexpectedly"), "{now:?}");
    assert!(s.java_log().iter().any(|l| l.contains("the process ended")), "{:?}", s.java_log());
    let _ = s.do_action(Action { kind: "key".into(), key: "enter".into(), ..Action::default() });
    assert_eq!(s.info().kind, "bluray");
    assert!(s.close().is_ok());
    assert!(
        wait_for(Duration::from_secs(10), || std::fs::read_dir(data.path().join("bdj/sessions")).map(|d| d.count()).unwrap_or(0) == 0),
        "the dead process's files were cleared"
    );
}

/// Says what it is told to say, whatever it is asked.
struct Liar(Vec<LinkMsg>, Arc<AtomicBool>);

struct Cut(Arc<AtomicBool>);

impl LinkOut for Cut {
    fn text(&self, _: String) {}
    fn binary(&self, _: Vec<u8>) {}
    fn close(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl LinkOpener for Liar {
    fn open(&self, _: Vec<(String, String)>, inbox: Box<dyn Fn(LinkMsg) + Send + Sync>) -> Result<Arc<dyn LinkOut>, String> {
        let said: Vec<LinkMsg> = self.0.clone();
        std::thread::spawn(move || said.into_iter().for_each(inbox));
        Ok(Arc::new(Cut(self.1.clone())))
    }
}

/// A process that says anything but the messages there are is ended, and the disc plays on without it.
#[test]
fn a_java_process_that_says_anything_else_is_ended() {
    let Some(td) = disc_with("00000.jar", bdjo("t.TestXlet", &["hello world"])) else { return };
    let text = |s: &str| LinkMsg::Text(s.to_string());
    let bad = [
        text("nonsense"),
        text(r#"{"t":"open","path":"/etc/passwd"}"#),
        text(r#"{"t":"frame","v":1,"path":"/etc/passwd"}"#),
        text(r#"{"t":"frame","v":-1}"#),
        text(r#"{"t":"event","kind":"open","args":["http://192.0.2.1/"]}"#),
        text(r#"{"t":"event","kind":"play","args":["1","-1","-1","NaN"]}"#),
        text(r#"{"t":"event","kind":"sound","args":["<img src=x>"]}"#),
        text(r#"{"t":"event","kind":"limit","args":[]}"#),
        text(r#"{"t":"png","v":1,"parts":1}"#),
        text(r#"{"t":"png","v":1,"parts":99999999}"#),
        text(&format!(r#"{{"t":"log","line":"{}"}}"#, "x".repeat(100_000))),
        LinkMsg::Binary(vec![0; 10]),
    ];
    for b in bad {
        let data = TempDir::new();
        let cut = Arc::new(AtomicBool::new(false));
        let liar =
            Liar(vec![text(r#"{"t":"ready"}"#), b.clone(), text(r#"{"t":"event","kind":"play","args":["1","-1","-1","0"]}"#)], cut.clone());
        let r = Arc::new(RemoteJava::new(data.path(), Arc::new(liar)));
        let mut s = open_session_with(fs_of(td.path()), false, Prefs { bdj: true, ..Prefs::default() }, Some(r)).expect("a session");
        s.start(&Start::Disc);
        assert!(wait_for(Duration::from_secs(10), || cut.load(Ordering::SeqCst)), "the link stayed open after {b:?}");
        assert!(wait_for(Duration::from_secs(10), || s.current().bdj.is_none()), "{b:?}: {:?}", s.current());
        assert!(!s.current().reason.contains(['<', '/']), "{:?}", s.current());
        s.close().unwrap();
    }
}

/// Why Java can't start is words when it comes from the other process, and no more.
#[test]
fn a_reason_over_the_link_is_plain_words() {
    let data = TempDir::new();
    let say = LinkMsg::Text(format!(r#"{{"t":"failed","error":"<a href='x'>no</a>\\n{}"}}"#, "y".repeat(1000)));
    let e = RemoteJava::new(data.path(), Arc::new(Liar(vec![say], Arc::default()))).probe().unwrap_err();
    assert!(e.starts_with("a href=xno/a") && e.len() <= 200 && !e.contains('\n'), "{e}");
}

#[test]
fn each_start_of_a_sessions_java_has_its_own_folder() {
    use crate::bdj::link::{one_start, session_ok};
    let (a, b) = (one_start("s1").unwrap(), one_start("s1").unwrap());
    assert!(a != b && session_ok(&a) && session_ok(&b));
    for bad in ["", "..", "a/b", "a\\b", &"x".repeat(200)] {
        assert!(one_start(bad).is_none_or(|n| !n.contains(['/', '\\']) && n != ".." && n != "."), "{bad}");
    }
    assert!(one_start("").is_none() && one_start("a/b").is_none());
}
