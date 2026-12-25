// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Runs a disc's BD-J applications. They are Java programs, so they need a Java runtime: a small one
//! comes in the package (`scripts/java-runtime.sh`; see [`bundled_java`]), under OpenJDK's own licence, and
//! is started as a separate program. No other Java is ever started, whatever is installed. What is ours is the small
//! platform (`runtime.jar`) that disc applications link against, drawing into an off-screen picture and talking to
//! this side over a pipe.
//!
//! A disc is untrusted input, and here it is also code. The runtime loads a disc's classes through a
//! default-deny list, with no network, processes, native code or reflection and file access only to
//! the disc's own areas; the process has a memory limit and dies with the session; and it stays off
//! until the owner turns it on.
//!
//! The process is in a box of the system's as well ([`outer_box`]), and its limits are watched from this side of the
//! pipe.

pub(crate) mod check;
pub(crate) mod confine;
mod handed;
mod here;
pub(crate) mod host;
pub(crate) mod keep;
pub(crate) mod limits;
pub(crate) mod link;
pub(crate) mod local;
pub(crate) mod proc;
pub(crate) mod room;
pub(crate) mod said;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub use check::{jdk_classes, missing_classes};
pub use confine::{OuterBox, outer_box};
#[cfg(all(unix, test))]
pub(crate) use handed::start_with;
pub use handed::{Over, Pipes, Starter};
#[cfg(unix)]
pub use handed::{Started, start_for};
pub use here::{CANT_RUN, Here, Why, here, here_in_room, java_runs_in_rooms};
#[cfg(test)]
pub(crate) use host::Without;
pub use host::{Event, Host, Options, export_program, sync_lines, title_lines};
pub use limits::{Limits, ProcUsage};
pub use link::{LinkMsg, LinkOpener, LinkOut, LinkServer, RemoteJava, serve_link, serve_link_in_rooms};
pub use local::{JavaProbe, LocalJava};
pub use room::{RoomAsk, RoomHost, RoomOpened, RoomOver};

use crate::{Error, Result};

/// For a person: Windows' box didn't let Java start, and without the box it isn't started.
#[cfg(windows)]
const CANT_RUN_HERE: &str = "Java can't run safely on this computer yet";

/// The platform's jar, written next to the sessions' files for Java to read.
#[cfg(not(feature = "trial-open"))]
pub(crate) static RUNTIME_JAR: &[u8] = include_bytes!("../../../../bdj/runtime.jar");
/// For the run that tries the room by itself: a plain program with none of the platform's rules.
#[cfg(feature = "trial-open")]
pub(crate) static RUNTIME_JAR: &[u8] = include_bytes!("../../../../bdj/testdata/open.jar");

/// Frame size of the graphics plane.
pub const WIDTH: usize = 1920;
/// Frame size of the graphics plane.
pub const HEIGHT: usize = 1080;

/// A Java runtime to start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Java {
    /// The program.
    pub path: PathBuf,
    /// Its version, once probed.
    pub version: String,
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

/// Where the package's Java runtime is, when the program was told ([`set_bundled_java`]).
static BUNDLED: OnceLock<PathBuf> = OnceLock::new();

/// Says where the Java runtime that comes with this program is (its `java`), for a program that isn't where a
/// module's package has it. The first one said is kept, and only one `scripts/java-runtime.sh` made is used.
pub fn set_bundled_java(program: PathBuf) {
    let _ = BUNDLED.set(program);
}

/// The Java runtime that comes with this program: the one it was told of, else the one in the module's
/// package it runs from. `None` when neither is there, as in a build without one.
pub fn bundled_java() -> Option<PathBuf> {
    let told = BUNDLED.get().filter(|p| p.is_file() && is_ours(p)).cloned();
    told.or_else(|| packaged_java(&std::env::current_exe().ok()?))
}

/// The runtime of the package a program is in: `bundled/<platform>/java/bin/java` for one at
/// `bin/<platform>/<program>`. Nowhere else is looked.
pub(crate) fn packaged_java(program: &Path) -> Option<PathBuf> {
    let platform = program.parent()?;
    let bin = platform.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let java = bin.parent()?.join("bundled").join(platform.file_name()?).join("java").join("bin").join(exe_name());
    (java.is_file() && is_ours(&java)).then_some(java)
}

/// Whether a Java is one `scripts/java-runtime.sh` made, without the parts a menu never needs: it says so beside
/// itself, and what every installed Java has isn't there.
fn is_ours(java: &Path) -> bool {
    let Some(home) = java.parent().and_then(Path::parent) else { return false };
    let never = ["lib/jrt-fs.jar", "lib/security/cacerts", "conf/net.properties"];
    home.join("runtime.txt").is_file() && !never.iter().any(|f| home.join(f).exists())
}

impl Java {
    /// The Java to run: the one that comes with this program ([`bundled_java`]), and no other. Nothing else on the
    /// machine is looked for or used, and nobody can name one. The result is checked by [`Java::probe`].
    pub fn bundled() -> Result<Java> {
        let missing = "no Java found: the one that comes with this program is missing from this copy";
        Ok(Java { path: bundled_java().ok_or_else(|| Error::other(missing))?, version: String::new() })
    }

    /// The Java a test names: a program, or a folder holding `bin`. Only in test builds.
    #[cfg(any(test, feature = "synth"))]
    pub fn for_test(named: &str) -> Result<Java> {
        let mut path = PathBuf::from(named);
        if path.is_dir() {
            path = path.join("bin").join(exe_name());
        }
        if path.is_file() { Ok(Java { path, version: String::new() }) } else { Err(Error::other(format!("no Java found at {named}"))) }
    }

    /// Checks that this Java can run the platform (a stripped-down runtime without graphics cannot),
    /// and reports its version. `cache_dir` is where the runtime's jar is written.
    pub fn probe(&mut self, cache_dir: &Path) -> Result<String> {
        self.probe_by(cache_dir, None)
    }

    /// [`Java::probe`], in a room where one is given.
    pub(crate) fn probe_by(&mut self, cache_dir: &Path, way: Option<&room::Way>) -> Result<String> {
        let jar = write_runtime(cache_dir)?;
        let out = self
            .ask(cache_dir, &jar, "probe", None, Duration::from_secs(20), way)
            .map_err(|e| Error::other(format!("this Java cannot run BD-J ({e}): ")))?;
        // Windows ended it before its first word: the reason is for a person, who can do nothing about the number.
        #[cfg(windows)]
        if confine::sys::never_ran(&out.status) {
            return Err(Error::other(CANT_RUN_HERE));
        }
        if !out.ok {
            return Err(Error::other(format!("this Java cannot run BD-J ({}): {}", out.status, last_line(&out.stderr))));
        }
        let line = out.stdout.trim();
        let Some(v) = line.strip_prefix("ok ").and_then(said::version) else {
            return Err(Error::other(format!("this Java cannot run BD-J: {}", last_line(&out.stderr))));
        };
        self.version = v.to_string();
        Ok(self.version.clone())
    }

    /// Says which of the named Java library classes the sandbox would not let a disc link. The
    /// list lives in the runtime, so Java answers.
    pub fn refused(&self, cache_dir: &Path, names: &[String]) -> Result<Vec<String>> {
        let jar = write_runtime(cache_dir)?;
        let input = format!("{}\n", names.join("\n")).into_bytes();
        let out = self.ask(cache_dir, &jar, "refused", Some(input), Duration::from_secs(30), None)?;
        if !out.ok {
            return Err(Error::other(format!("Java stopped: {}", out.status)));
        }
        let said = out.stdout.lines().filter_map(|l| l.trim().strip_prefix("refused "));
        // Only names it was asked about.
        Ok(said.filter(|n| names.iter().any(|a| a == n)).map(str::to_string).collect())
    }

    /// Asks the runtime something, in the box a disc's programs run in: a Java that can't run there can't run them.
    fn ask(
        &self,
        cache_dir: &Path,
        jar: &Path,
        what: &str,
        input: Option<Vec<u8>>,
        limit: Duration,
        way: Option<&room::Way>,
    ) -> Result<Captured> {
        static ASKED: AtomicU64 = AtomicU64::new(0);
        let n = ASKED.fetch_add(1, Ordering::Relaxed);
        let dir = std::path::absolute(cache_dir)?.join(format!("ask-{}-{n}", std::process::id()));
        let places = confine::Places::of(std::path::absolute(jar)?, &dir);
        for d in [&places.disc, &places.temp, &places.store] {
            std::fs::create_dir_all(d)?;
        }
        let mut args = jvm_args(&self.path, &places.jar);
        args.extend(["witty.bdj.Main", ".", ".", ".", what].map(str::to_string));
        let started = match way {
            Some(w) => room::start(w, &self.path, &args, &places),
            None => proc::start(&self.path, &args, &places, None),
        };
        let out = started.map_err(Error::from).and_then(|s| run_capture(s, input, limit));
        let _ = std::fs::remove_dir_all(&dir);
        out
    }
}

/// Puts runtime.jar where Java can read it.
pub(crate) fn write_runtime(dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let p = dir.join("wittybluray-bdj.jar");
    if std::fs::read(&p).is_ok_and(|b| b == RUNTIME_JAR) {
        return Ok(p);
    }
    std::fs::write(&p, RUNTIME_JAR)?;
    Ok(p)
}

/// The runtime's options: the full JIT (menus respond as fast as the machine can), the serial collector (one
/// disc's menus are one user's), memory limits a disc's menus fit in, and an exit, not a hang, past them.
pub(crate) fn jvm_args(java: &Path, jar: &Path) -> Vec<String> {
    // Its own fonts, where it has them: the system's aren't looked for.
    let fonts = java.parent().and_then(Path::parent).map(|h| h.join("lib/fontconfig.properties")).filter(|f| f.is_file());
    let fonts = fonts.map(|f| format!("-Dsun.awt.fontconfig={}", f.display()));
    [
        "-XX:+IgnoreUnrecognizedVMOptions",
        "-Xmx192m",
        "-Xss512k",
        "-XX:+UseSerialGC",
        "-XX:+ExitOnOutOfMemoryError",
        "-Xshare:auto",
        "-XX:MaxDirectMemorySize=32m",
        "-XX:MaxMetaspaceSize=96m",
        "-XX:CompressedClassSpaceSize=64m",
        "-XX:ReservedCodeCacheSize=32m",
        "-XX:-UsePerfData",
        // Nobody attaches to it, and it loads no agent.
        "-XX:+DisableAttachMechanism",
        "-XX:-EnableDynamicAgentLoading",
        // Who the viewer is, and where: it isn't told.
        "-Duser.name=viewer",
        "-Duser.home=/",
        "-Duser.timezone=UTC",
        "-Duser.language=en",
        "-Duser.country=US",
        "-Djava.awt.headless=true",
        "-Dfile.encoding=UTF-8",
        "-Djavax.xml.accessExternalDTD=",
        "-Djavax.xml.accessExternalSchema=",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain(fonts)
    .chain(["-cp".to_string()])
    .chain(std::iter::once(jar.to_string_lossy().into_owned()))
    .collect()
}

pub(crate) fn last_line(s: &str) -> String {
    s.trim().lines().next_back().unwrap_or("").trim().to_string()
}

/// What a short-lived program printed.
pub(crate) struct Captured {
    pub ok: bool,
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

/// Follows a program to its end, within `limit`, feeding it `input`. A program that hangs is killed.
fn run_capture(started: proc::Started, input: Option<Vec<u8>>, limit: Duration) -> Result<Captured> {
    let proc::Started { mut process, mut stdin, stdout, stderr } = started;
    std::thread::spawn(move || {
        use std::io::Write;
        let _ = stdin.write_all(&input.unwrap_or_default()); // then it is closed
    });
    fn drain(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.by_ref().take(16 << 20).read_to_end(&mut b);
            b
        })
    }
    let (out, err) = (drain(stdout), drain(stderr));
    let end = Instant::now() + limit;
    let ended = loop {
        if let Some(s) = process.try_wait()? {
            break s;
        }
        if Instant::now() >= end {
            let _ = process.end();
            return Err(Error::other("it did not answer in time"));
        }
        std::thread::sleep(proc::LOOK);
    };
    let text = |h: std::thread::JoinHandle<Vec<u8>>| h.join().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    Ok(Captured { ok: ended.ok, status: ended.text, stdout: text(out), stderr: text(err) })
}
