// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Java as a child of this process: [`LocalJava`] starts the disc's applications for a session and
//! hands it their events. The player, the command line and the tests use it; a module runs Java in a
//! process of its own with [`RemoteJava`](super::RemoteJava) instead. The limits on the process (memory, threads, processor time) are watched in here,
//! by whoever starts Java.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::link::session_ok;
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
}

impl LocalJava {
    /// The Java that comes with the program, with its files under `data_dir`. Working folders left by a run that did
    /// not end well are cleared.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let l = Self::at(data_dir);
        let _ = std::fs::remove_dir_all(l.root().join("sessions"));
        l
    }

    /// [`LocalJava::new`] with other sessions of this folder left as they are.
    pub(crate) fn at(data_dir: impl Into<PathBuf>) -> Self {
        LocalJava {
            #[cfg(any(test, feature = "synth"))]
            named: None,
            data_dir: data_dir.into(),
            limits: None,
        }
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
        Java::bundled()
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
        Ok(match j.probe(&self.root()) {
            Ok(version) => JavaProbe { version, path, cant_run: String::new() },
            Err(e) => JavaProbe { version: String::new(), path, cant_run: e.to_string() },
        })
    }
}

impl JavaLauncher for LocalJava {
    fn start(&self, disc: &Arc<Disc>, session: &str, sink: Arc<dyn JavaSink>) -> Result<Arc<dyn JavaHost>, String> {
        if !session_ok(session) {
            return Err("the session's name is unusable".to_string());
        }
        if self.data_dir.as_os_str().is_empty() {
            return Err("no folder to write to was given, so a disc's Java programs can't run".to_string());
        }
        let java = self.java().map_err(|e| e.to_string())?;
        let root = self.root();
        let mut o = Options::new(java, root.clone(), root.join("sessions").join(session), root.join("discs").join(storage_key(disc)));
        o.limits = self.limits;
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

/// Names a disc's storage: the same however the disc is reached and from one start to the next, and
/// different for a different disc. Scores and bookmarks belong to the disc's program, so that is what
/// it is worked out from.
pub fn storage_key(d: &Disc) -> String {
    let mut h = Sha256::new();
    h.update(d.label.as_bytes());
    for f in ["index.bdmv", "MovieObject.bdmv"] {
        if let Ok(b) = d.read_program_file(f, 4 << 20) {
            h.update(&b);
        }
    }
    let mut add = |o: &crate::IndexObject| {
        if o.kind == crate::ObjectKind::Bdj
            && let Ok(b) = d.bdj_object(&o.bdj_name)
        {
            h.update(format!("{} {:?} {:?};", b.name, b.playlists, b.apps).as_bytes());
        }
    };
    add(&d.index.first_play);
    add(&d.index.top_menu);
    for t in &d.index.titles {
        add(&t.object);
    }
    h.finish().iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// SHA-256, for names that must not change between builds.
pub(crate) struct Sha256 {
    h: [u32; 8],
    buf: Vec<u8>,
    len: u64,
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
    0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
    0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
    0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
    0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
    0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    pub(crate) fn new() -> Self {
        Sha256 {
            h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19],
            buf: Vec::new(),
            len: 0,
        }
    }

    pub(crate) fn update(&mut self, b: &[u8]) {
        self.len += b.len() as u64;
        self.buf.extend_from_slice(b);
        let full = self.buf.len() / 64 * 64;
        let blocks: Vec<u8> = self.buf.drain(..full).collect();
        for c in blocks.chunks_exact(64) {
            self.block(c);
        }
    }

    fn block(&mut self, c: &[u8]) {
        let mut w = [0u32; 64];
        for (i, v) in c.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([v[0], v[1], v[2], v[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = self.h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (h, v) in self.h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }

    pub(crate) fn finish(mut self) -> [u8; 32] {
        let bits = self.len * 8;
        let mut pad = vec![0x80u8];
        while (self.buf.len() + pad.len()) % 64 != 56 {
            pad.push(0);
        }
        pad.extend_from_slice(&bits.to_be_bytes());
        let len = self.len;
        self.update(&pad);
        self.len = len;
        let mut out = [0u8; 32];
        for (o, h) in out.chunks_exact_mut(4).zip(self.h) {
            o.copy_from_slice(&h.to_be_bytes());
        }
        out
    }
}
