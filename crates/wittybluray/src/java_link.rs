// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's Java (BD-J) programs run in the module's second process, `bdj`, never in the main one: a
//! disc that misbehaves, or Java that dies, takes down only that process, and the session in the main
//! process plays the disc on from its playlists.
//!
//! The main process reaches `bdj` over a socket the host relays between them (the route `bdjLink`):
//! [`SocketLink`] is that socket as the engine's [`LinkOpener`], for its `RemoteJava`, and [`run_bdj`]
//! is the `bdj` process, which answers each socket with the engine's `serve_link`. The host starts
//! `bdj` when a socket is opened, keeps it while one is, and stops it when it has been idle a while.
//! `bdj` alone has the `programs` permission; the main process can't start Java at all.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use witty::{Cx, HostClient, HostSockets, Message, Problem, Socket};
use witty_bluray::bdj::{LinkMsg, LinkOpener, LinkOut, serve_link};

/// The route both processes speak over.
pub const LINK_OPERATION: &str = "bdjLink";
/// The names of the link's query a session's side sends.
const QUERY: [&str; 3] = ["session", "key", "probe"];
/// How long the `bdj` process may take to answer a new socket.
const OPEN_WITHIN: Duration = Duration::from_secs(30);

/// The main process's own client of the host, and its runtime, kept when it starts: the engine opens
/// links from its own threads, outside any request.
static HOST: OnceLock<(HostClient, tokio::runtime::Handle)> = OnceLock::new();

/// Keeps the main process's client of the host for [`SocketLink`] and the libbluray link. Called once, as the process starts.
pub fn remember_host(cx: &Cx) {
    let _ = HOST.set((cx.host_as_module().clone(), tokio::runtime::Handle::current()));
    let _ = RUNTIME_THREAD.set(std::thread::current().id());
}

/// The thread of the main process's runtime (it has one): [`SocketLink`] waits, so it refuses to run there.
static RUNTIME_THREAD: OnceLock<std::thread::ThreadId> = OnceLock::new();

/// The main process's client of the host and its runtime, once it has started: for the engine's threads,
/// which ask the other processes outside any request.
pub fn main_host() -> Option<(HostClient, tokio::runtime::Handle)> {
    HOST.get().cloned()
}

/// What is sent on a socket, in order.
enum Out {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

struct Sending(UnboundedSender<Out>);

impl LinkOut for Sending {
    fn text(&self, s: String) {
        let _ = self.0.send(Out::Text(s));
    }
    fn binary(&self, b: Vec<u8>) {
        let _ = self.0.send(Out::Binary(b));
    }
    fn close(&self) {
        let _ = self.0.send(Out::Close);
    }
}

/// Opens the link's socket.
async fn open(host: &HostClient, query: &[(String, String)]) -> Result<Socket, Problem> {
    let q: Vec<(&str, &str)> = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    host.socket(LINK_OPERATION, &[], &q).await
}

/// Carries a socket both ways until either side ends it: what comes in goes to `inbox` (on a thread
/// of its own, so the engine's locks never hold up this process's one runtime thread), and what the
/// engine sends goes out in order. Says why it ended, when nobody asked it to.
async fn carry(mut s: Socket, mut out: tokio::sync::mpsc::UnboundedReceiver<Out>, inbox: std::sync::mpsc::Sender<LinkMsg>) {
    let why = loop {
        tokio::select! {
            m = s.recv() => match m {
                Some(Message::Text(t)) => drop(inbox.send(LinkMsg::Text(t))),
                Some(Message::Binary(b)) => drop(inbox.send(LinkMsg::Binary(b))),
                None => break Some("the link to the other process closed".to_string()),
            },
            o = out.recv() => {
                let sent = match o {
                    Some(Out::Text(t)) => s.send(t).await,
                    Some(Out::Binary(b)) => s.send(b).await,
                    Some(Out::Close) | None => break None,
                };
                if let Err(p) = sent {
                    break Some(p.to_string());
                }
            }
        }
    };
    drop(s);
    let _ = inbox.send(LinkMsg::Closed(why));
}

/// What a link that couldn't be opened says. Without the `programs` permission the host never starts
/// `bdj` and refuses the link (403 WM2003): that is an administrator's choice, said as one.
pub fn refused_or(p: &Problem) -> String {
    if p.status == 403 && p.code == "WM2003" { REFUSED.to_string() } else { format!("the Java process couldn't be reached: {p}") }
}

/// What is said when the administrator didn't allow Java.
pub const REFUSED: &str =
    "Java menus aren't allowed on this server: an administrator didn't grant this module the permission to start Java";

/// The link from the main process to `bdj`: a socket of the route `bdjLink`.
pub struct SocketLink;

impl LinkOpener for SocketLink {
    fn open(&self, query: Vec<(String, String)>, inbox: Box<dyn Fn(LinkMsg) + Send + Sync>) -> Result<Arc<dyn LinkOut>, String> {
        // It waits for the socket, so it must never run on the one thread of the runtime that opens it.
        if RUNTIME_THREAD.get() == Some(&std::thread::current().id()) {
            return Err("the link was opened on the main process's runtime thread; open it from a blocking thread".to_string());
        }
        let Some((host, rt)) = HOST.get().cloned() else {
            return Err("the module's main process hasn't started".to_string());
        };
        let (in_tx, in_rx) = std::sync::mpsc::channel::<LinkMsg>();
        std::thread::spawn(move || {
            while let Ok(m) = in_rx.recv() {
                let last = matches!(m, LinkMsg::Closed(_));
                inbox(m);
                if last {
                    return;
                }
            }
        });
        let (tx, rx) = unbounded_channel::<Out>();
        let (opened_tx, opened_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        rt.spawn(async move {
            match open(&host, &query).await {
                Ok(s) => {
                    let _ = opened_tx.send(Ok(()));
                    carry(s, rx, in_tx).await;
                }
                Err(p) => drop(opened_tx.send(Err(refused_or(&p)))),
            }
        });
        match opened_rx.recv_timeout(OPEN_WITHIN) {
            Ok(Ok(())) => Ok(Arc::new(Sending(tx))),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                let _ = tx.send(Out::Close);
                Err("the Java process didn't answer".to_string())
            }
        }
    }
}

/// The package's Java runtime, as `witty.json`'s `programs` names it (the host's names have no `.exe`).
pub const BUNDLED_JAVA: &str = "java/bin/java";

/// The `bdj` process: answers each link with Java on the session's program files.
pub async fn run_bdj() -> std::process::ExitCode {
    witty::Module::new()
        .start(|cx| async move {
            // The host says where the package's Java is. When it doesn't, the engine looks in the package itself.
            match cx.host_as_module().list_tools().await {
                Ok(t) => {
                    if let Some(j) = t.tools.into_iter().find(|t| t.name == BUNDLED_JAVA) {
                        witty_bluray::bdj::set_bundled_java(j.path.into());
                    }
                }
                Err(p) => eprintln!("wittybluray: the host didn't say where the package's Java is: {p}"),
            }
            Ok(())
        })
        .socket(LINK_OPERATION, answer)
        .run()
        .await
}

/// One link, on `bdj`'s side.
async fn answer(_: Cx, s: Socket) -> Result<(), Problem> {
    let data = witty::data().unwrap_or_default();
    let query: Vec<(String, String)> = QUERY.iter().filter_map(|k| s.query(k).map(|v| ((*k).to_string(), v.to_string()))).collect();
    let (tx, rx) = unbounded_channel::<Out>();
    let out: Arc<dyn LinkOut> = Arc::new(Sending(tx));
    // Java's side on a thread of its own: starting Java waits for it, and what Java does arrives on
    // the engine's threads.
    let (in_tx, in_rx) = std::sync::mpsc::channel::<LinkMsg>();
    std::thread::spawn(move || {
        // Always the package's own Java: nothing that comes over the link or from a setting names a program.
        let server = serve_link(&data, "", None, &query, out);
        while let Ok(m) = in_rx.recv() {
            let last = matches!(m, LinkMsg::Closed(_));
            server.hear(m);
            if last {
                return;
            }
        }
    });
    carry(s, rx, in_tx).await;
    Ok(())
}
