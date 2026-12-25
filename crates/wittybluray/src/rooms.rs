// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's Java in a room of the server's: the `bdj` process names the package's Java and the few folders it needs, and
//! the server starts it closed all round (`startRoom`; `rooms.bdj` in witty.json). What comes back is one channel, the
//! program's standard input and output. The module never starts Java itself.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{ReadHalf, WriteHalf};
use tokio_util::io::SyncIoBridge;
use witty::host::{RoomEnded, RoomEndedWhy, RoomRead, RoomStart, RoomWrite};
use witty::{HostClient, Problem};
use witty_bluray::bdj::{RoomAsk, RoomHost, RoomOpened, RoomOver};

/// Its name in `rooms` of witty.json.
pub const ROOM: &str = "bdj";
/// How long the server may take to answer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(30);
/// How long the channel may take to open: the server waits ten seconds for it.
const OPENS_WITHIN: Duration = Duration::from_secs(8);
/// The most ends that are remembered for whoever hasn't asked yet.
const MOST_HEARD: usize = 64;

/// The rooms whose end the server told of (`room.ended`), the oldest first.
static HEARD: Mutex<Vec<(String, RoomOver)>> = Mutex::new(Vec::new());

fn heard() -> MutexGuard<'static, Vec<(String, RoomOver)>> {
    HEARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a room ended, in a few words.
fn over(e: RoomEnded) -> RoomOver {
    let (ok, text) = match (&e.why, e.code) {
        (RoomEndedWhy::Ended, Some(0)) => (true, "it ended".to_owned()),
        (RoomEndedWhy::Ended, Some(c)) => (false, format!("exit code: {c}")),
        (RoomEndedWhy::Stopped | RoomEndedWhy::Module, _) => (true, "it was stopped".to_owned()),
        (RoomEndedWhy::Memory, _) => (false, "it used too much memory".to_owned()),
        (RoomEndedWhy::Time, _) => (false, "it ran too long".to_owned()),
        (RoomEndedWhy::Processor, _) => (false, "it kept the processor too busy".to_owned()),
        (RoomEndedWhy::Threads, _) => (false, "it started too many threads".to_owned()),
        _ => (false, "it crashed".to_owned()),
    };
    RoomOver { ok, text, log: e.log }
}

/// `room.ended`.
pub async fn ended(_: witty::Cx, event: witty::module::Event) -> Result<(), Problem> {
    let Ok(e) = serde_json::from_value::<RoomEnded>(event.data) else { return Ok(()) };
    let mut all = heard();
    if all.len() >= MOST_HEARD {
        all.remove(0);
    }
    all.push((e.id.clone(), over(e)));
    Ok(())
}

/// The server's rooms, asked for from the engine's own threads.
#[derive(Clone)]
pub struct Rooms {
    /// The process's client of the server.
    pub host: HostClient,
    /// The process's runtime, which carries the channels.
    pub rt: tokio::runtime::Handle,
}

impl std::fmt::Debug for Rooms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Rooms")
    }
}

/// What a refusal says to a person.
fn said(p: &Problem) -> io::Error {
    io::Error::other(if p.detail.is_empty() { p.to_string() } else { p.detail.clone() })
}

impl Rooms {
    fn ask<T>(&self, f: impl Future<Output = Result<T, Problem>>) -> io::Result<Result<T, Problem>> {
        self.rt.block_on(async { tokio::time::timeout(ANSWERS_WITHIN, f).await }).map_err(io::Error::from)
    }
}

/// What the server is asked for. The program is the manifest's to name.
pub fn start_of(ask: &RoomAsk) -> io::Result<RoomStart> {
    // `<package>/bundled/<platform>/java`: the package's folder is three up.
    let package = ask.runtime.ancestors().nth(3).ok_or(io::ErrorKind::InvalidInput)?;
    let runtime = ask.runtime.strip_prefix(package).map_err(io::Error::other)?;
    let runtime: Option<Vec<&str>> = runtime.iter().map(|p| p.to_str()).collect();
    let runtime = runtime.ok_or(io::ErrorKind::InvalidInput)?.join("/");
    let mut read = vec![RoomRead { package: Some(runtime), ..Default::default() }];
    read.extend(ask.read.iter().map(|d| RoomRead { data: Some(d.clone()), ..Default::default() }));
    // Its memory and time are the manifest's. Java makes code as it runs, or stops at once.
    Ok(RoomStart {
        room: ROOM.to_owned(),
        args: ask.args.clone(),
        read,
        write: Some(RoomWrite { data: ask.write.clone() }),
        jit: Some(true),
        ..Default::default()
    })
}

impl RoomHost for Rooms {
    fn support(&self) -> Result<(), String> {
        let s = self.ask(self.host.get_room_support()).map_err(|e| e.to_string())?.map_err(|p| said(&p).to_string())?;
        if s.available { Ok(()) } else { Err(format!("{} {}", witty_bluray::bdj::CANT_RUN, s.missing.join(" ")).trim().to_owned()) }
    }

    fn open(&self, ask: &RoomAsk) -> io::Result<RoomOpened> {
        let start = start_of(ask)?;
        let r = self.ask(self.host.start_room(&start))?.map_err(|p| said(&p))?;
        let channel = self.rt.block_on(async { tokio::time::timeout(OPENS_WITHIN, witty::socket::connect(&r.channel)).await });
        let channel = match channel.map_err(io::Error::from).flatten() {
            Ok(c) => c,
            Err(e) => {
                let _ = self.stop(&r.id);
                return Err(e);
            }
        };
        let (from, to) = tokio::io::split(channel);
        Ok(RoomOpened {
            id: r.id,
            read: r.read.into_iter().map(PathBuf::from).collect(),
            write: r.write.unwrap_or_default().into(),
            stdin: Box::new(Input(SyncIoBridge::new_with_handle(to, self.rt.clone()))),
            stdout: Box::new(Output(SyncIoBridge::new_with_handle(from, self.rt.clone()))),
        })
    }

    fn over(&self, id: &str) -> Option<RoomOver> {
        let mut all = heard();
        let at = all.iter().position(|(i, _)| i == id)?;
        Some(all.remove(at).1)
    }

    fn stop(&self, id: &str) -> io::Result<bool> {
        match self.ask(self.host.stop_room(id))? {
            Ok(()) => Ok(true),
            Err(p) if p.status == 404 => Ok(false),
            Err(p) => Err(said(&p)),
        }
    }
}

type Stream = witty::socket::Stream;

/// What the program says.
struct Output(SyncIoBridge<ReadHalf<Stream>>);

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// The program's input, which ends when this is dropped.
struct Input(SyncIoBridge<WriteHalf<Stream>>);

impl Write for Input {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_names_the_package_and_the_data_folder_only() {
        let ask = RoomAsk {
            runtime: "/p/m/bundled/linux-x64/java".into(),
            read: vec!["bdj/x.jar".into(), "bdj/sessions/a.0/vfs".into()],
            write: "bdj/sessions/a.0/own".into(),
            args: vec!["-Xmx192m".into()],
        };
        let s = serde_json::to_value(start_of(&ask).unwrap()).unwrap();
        let want = serde_json::json!({
            "room": "bdj", "args": ["-Xmx192m"], "jit": true, "write": {"data": "bdj/sessions/a.0/own"},
            "read": [{"package": "bundled/linux-x64/java"}, {"data": "bdj/x.jar"}, {"data": "bdj/sessions/a.0/vfs"}],
        });
        assert_eq!(s, want);
    }

    /// Only the server can look at what a room uses, so the manifest has it hold a disc's Java to two cores and to the
    /// threads the engine's own watch allows elsewhere. A server that knows no such limits doesn't take this manifest.
    #[test]
    fn the_server_holds_its_processor_time_and_threads() {
        let m = witty_manifest::parse(include_str!("../../../witty.json")).unwrap();
        let (room, most) = (&m.rooms[ROOM], witty_bluray::bdj::Limits::default());
        assert!(room.threads.is_some_and(|t| (1..=most.threads).contains(&(t as usize))), "{:?}", room.threads);
        assert!(room.cpu.is_some_and(|c| c > 0.0 && c <= 2.0), "{:?}", room.cpu);
        assert!(most.cores <= 2.0);
    }

    #[test]
    fn an_end_is_said_in_words() {
        let e = |why, code| over(RoomEnded { why, code, ..Default::default() });
        assert!(e(RoomEndedWhy::Ended, Some(0)).ok && e(RoomEndedWhy::Stopped, None).ok);
        for bad in [
            e(RoomEndedWhy::Ended, Some(3)),
            e(RoomEndedWhy::Memory, None),
            e(RoomEndedWhy::Time, None),
            e(RoomEndedWhy::Processor, None),
            e(RoomEndedWhy::Threads, None),
            e(RoomEndedWhy::Crashed, None),
        ] {
            assert!(!bad.ok && !bad.text.is_empty(), "{bad:?}");
        }
    }
}
