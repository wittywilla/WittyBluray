// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Java as a child of this process: [`LocalJava`] starts the disc's applications for a session and
//! hands it their events. The player, the command line and the tests use it; a module runs Java in a
//! process of its own with [`RemoteJava`](super::RemoteJava) instead. The limits on the process (memory, threads, processor time) are watched in here,
//! by whoever starts Java.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::handed::Starter;
use super::keep;
use super::link::one_start;
use super::room::{RoomHost, Way};
use super::{Event, Host, Java, Limits, Options};
use crate::open::Disc;
use crate::session::{JavaHost, JavaLauncher, JavaSink};
use crate::vm::Registers;

/// Whether the Java chosen can run a disc's programs (what a settings page shows).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaProbe {
    /// The Java's version.
    pub version: String,
    /// Where it is.
    pub path: String,
    /// Java was found and tried, and failed: why.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cant_run: String,
}

/// Starts a disc's Java applications as a child of this process. Its folders are inside the one it
/// is given to write to.
#[derive(Debug, Clone)]
pub struct LocalJava {
    /// The Java a test names. In what is shipped it is always [`Java::bundled`].
    #[cfg(any(test, feature = "synth"))]
    named: Option<String>,
    /// The folder this may write to.
    pub data_dir: PathBuf,
    /// What one process may use; `None` is [`Limits::default`].
    pub limits: Option<Limits>,
    /// Has the server start Java in a room; `None` is a process of this program's own, in its own box.
    rooms: Option<Arc<dyn RoomHost>>,
    /// Where this program may not start Java itself: who does.
    pub starter: Option<Arc<dyn Starter>>,
}

impl LocalJava {
    /// The Java that comes with the program, with its files under `data_dir`. Working folders left by a run that did
    /// not end well are cleared.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let l = Self::at(data_dir);
        keep::clear(&l.root().join("sessions"));
        l
    }

    /// [`LocalJava::new`] with other sessions of this folder left as they are.
    pub(crate) fn at(data_dir: impl Into<PathBuf>) -> Self {
        LocalJava {
            #[cfg(any(test, feature = "synth"))]
            named: None,
            data_dir: data_dir.into(),
            limits: None,
            rooms: None,
            starter: None,
        }
    }

    /// Has every Java started in a room. There is no other way then: where a room can't be, Java isn't started.
    pub(crate) fn in_rooms(mut self, rooms: Arc<dyn RoomHost>) -> crate::Result<Self> {
        // The server names the room's files by their real paths, and the arguments have to be the same.
        self.data_dir = std::fs::canonicalize(&self.data_dir)?;
        self.rooms = Some(rooms);
        Ok(self)
    }

    /// How rooms are asked for, when they are.
    pub(crate) fn way(&self) -> Option<Way> {
        self.rooms.clone().map(|host| Way { host, data: self.data_dir.clone() })
    }

    /// Uses this Java (a program, or a folder holding `bin`). Only in test builds.
    #[cfg(any(test, feature = "synth"))]
    pub fn with_java(mut self, path: &str) -> Self {
        self.named = Some(path.to_string());
        self
    }

    pub(crate) fn java(&self) -> crate::Result<Java> {
        #[cfg(any(test, feature = "synth"))]
        if let Some(j) = &self.named {
            return Java::for_test(j);
        }
        let mut java = Java::bundled()?;
        if self.rooms.is_some() {
            java.path = std::fs::canonicalize(&java.path)?;
        }
        Ok(java)
    }

    fn root(&self) -> PathBuf {
        self.data_dir.join("bdj")
    }

    /// Says which Java would be used, without running it.
    pub fn find(&self) -> crate::Result<JavaProbe> {
        let j = self.java()?;
        Ok(JavaProbe { path: j.path.display().to_string(), ..JavaProbe::default() })
    }

    /// Runs the Java found to see that it can run a disc's programs. A Java that cannot is an answer,
    /// not an error.
    pub fn probe(&self) -> crate::Result<JavaProbe> {
        let mut j = self.java()?;
        let path = j.path.display().to_string();
        Ok(match j.probe_by(&self.root(), self.way().as_ref()) {
            Ok(version) => JavaProbe { version, path, cant_run: String::new() },
            Err(e) => JavaProbe { version: String::new(), path, cant_run: e.to_string() },
        })
    }
}

impl JavaLauncher for LocalJava {
    fn start(&self, disc: &Arc<Disc>, session: &str, sink: Arc<dyn JavaSink>) -> Result<Arc<dyn JavaHost>, String> {
        let session = one_start(session).ok_or("the session's name is unusable")?;
        if self.data_dir.as_os_str().is_empty() {
            return Err("no folder to write to was given, so a disc's Java programs can't run".to_string());
        }
        let java = self.java().map_err(|e| e.to_string())?;
        let root = self.root();
        let mut o = Options::new(java, root.clone(), root.join("sessions").join(session), root.join("kept"));
        o.limits = self.limits;
        o.way = self.way();
        o.starter = self.starter.clone();
        let s = sink.clone();
        o.on_event = Some(Box::new(move |e: Event| s.event(e)));
        let s = sink.clone();
        o.on_frame = Some(Box::new(move |v| s.frame(v)));
        let s = sink.clone();
        o.log = Some(Box::new(move |l| s.log(l)));
        let s = sink;
        o.on_exit = Some(Box::new(move |err, stopped| s.exit(err, stopped)));
        let host = Host::start(disc, o).map_err(|e| e.to_string())?;
        Ok(Arc::new(LocalHost { host }))
    }
}

struct LocalHost {
    host: Host,
}

impl JavaHost for LocalHost {
    fn sync(&self, r: &Registers) {
        self.host.sync(r);
    }
    fn start_title(&self, title: i64, o: &crate::BDJObject) {
        self.host.start_title(title, o);
    }
    fn send(&self, line: &str) {
        if !line.contains(['\r', '\n']) {
            self.host.send(line);
        }
    }
    fn png(&self) -> (Vec<u8>, i64) {
        self.host.png()
    }
    fn version(&self) -> i64 {
        self.host.version()
    }
    fn close(&self) {
        self.host.close();
    }
}
