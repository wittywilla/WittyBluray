// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Runs a disc's BD-J applications. They are Java programs, so they need a Java runtime, which this
//! project does not ship: the owner installs any Java 8 or newer they choose, under that Java's own
//! licence, and this module starts it as a separate program. What is ours is the small platform
//! (`runtime.jar`) that disc applications link against, drawing into an off-screen picture and talking
//! to this side over a pipe.
//!
//! A disc is untrusted input, and here it is also code. The runtime loads a disc's classes through a
//! default-deny list, with no network, processes, native code or reflection and file access only to
//! the disc's own areas; the process has a memory limit and dies with the session; and it stays off
//! until the owner turns it on.
//!
//! The process runs in the program that holds the session, with std only: no namespaces (the host's
//! sandbox confines a module's children), and its limits are watched from this side of the pipe.

pub(crate) mod check;
pub(crate) mod confine;
pub(crate) mod host;
pub(crate) mod limits;
pub(crate) mod link;
pub(crate) mod local;
mod proc;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub use check::{jdk_classes, missing_classes};
pub use confine::confined;
pub use host::{Event, Host, Options, export_program, sync_lines, title_lines};
pub use limits::{Limits, ProcUsage};
pub use link::{LinkMsg, LinkOpener, LinkOut, LinkServer, RemoteJava, serve_link};
pub use local::{JavaProbe, LocalJava, storage_key};

use crate::{Error, Result};

/// The platform's jar, written next to the sessions' files for Java to read.
pub(crate) static RUNTIME_JAR: &[u8] = include_bytes!("../../../../bdj/runtime.jar");

/// Frame size of the graphics plane.
pub const WIDTH: usize = 1920;
/// Frame size of the graphics plane.
pub const HEIGHT: usize = 1080;

/// A Java runtime found on this machine.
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

/// Looks a program up in the PATH.
pub(crate) fn look_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let exe = if cfg!(windows) && !name.contains('.') { format!("{name}.exe") } else { name.to_string() };
    std::env::split_paths(&paths).map(|d| d.join(&exe)).find(|p| p.is_file())
}

/// Expands a pattern in which a whole path segment may be `*`, sorted.
pub(crate) fn glob(pattern: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![PathBuf::new()];
    for comp in pattern.components() {
        let seg = comp.as_os_str();
        let mut next = Vec::new();
        for base in &out {
            if seg == "*" {
                let dir = if base.as_os_str().is_empty() { PathBuf::from(".") } else { base.clone() };
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    let mut names: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
                    names.sort();
                    next.extend(names.into_iter().map(|n| base.join(n)));
                }
            } else {
                next.push(base.join(seg));
            }
        }
        out = next;
    }
    out.retain(|p| p.exists());
    out
}

fn install_globs() -> Vec<PathBuf> {
    if cfg!(windows) {
        // Every vendor keeps its runtimes in a folder of its own: look one level down in each.
        let mut out = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var).filter(|b| !b.is_empty()) {
                out.push(Path::new(&base).join("*").join("*"));
            }
        }
        out
    } else if cfg!(target_os = "macos") {
        ["/Library/Java/JavaVirtualMachines/*/Contents/Home", "/opt/homebrew/opt/openjdk", "/usr/local/opt/openjdk"]
            .iter()
            .map(PathBuf::from)
            .collect()
    } else {
        ["/usr/lib/jvm/*", "/usr/java/*", "/opt/java/*"].iter().map(PathBuf::from).collect()
    }
}

impl Java {
    /// Looks for Java: the path given (the setting; a folder means its `bin`), then JAVA_HOME, then
    /// the PATH, then the usual install folders. The result is checked by [`Java::probe`].
    pub fn find(explicit: &str) -> Result<Java> {
        let exe = exe_name();
        let mut tried: Vec<PathBuf> = Vec::new();
        if !explicit.is_empty() {
            let mut p = PathBuf::from(explicit);
            if p.is_dir() {
                p = p.join("bin").join(exe);
            }
            tried.push(p);
        } else {
            if let Some(h) = std::env::var_os("JAVA_HOME").filter(|h| !h.is_empty()) {
                tried.push(Path::new(&h).join("bin").join(exe));
            }
            if let Some(p) = look_path("java") {
                tried.push(p);
            }
            for pat in install_globs() {
                for m in glob(&pat).into_iter().rev() {
                    tried.push(m.join("bin").join(exe));
                }
            }
        }
        for p in tried {
            if p.is_file() {
                return Ok(Java { path: p, version: String::new() });
            }
        }
        Err(Error::other("no Java found: install any Java 8 or newer (an OpenJDK build), with its graphics libraries"))
    }

    /// Checks that this Java can run the platform (a stripped-down runtime without graphics cannot),
    /// and reports its version. `cache_dir` is where the runtime's jar is written.
    pub fn probe(&mut self, cache_dir: &Path) -> Result<String> {
        let jar = write_runtime(cache_dir)?;
        let mut cmd = Command::new(&self.path);
        cmd.args(jvm_args(&jar)).args(["witty.bdj.Main", ".", ".", ".", "probe"]);
        let out =
            run_capture(cmd, None, Duration::from_secs(20)).map_err(|e| Error::other(format!("this Java cannot run BD-J ({e}): ")))?;
        if !out.ok {
            return Err(Error::other(format!("this Java cannot run BD-J ({}): {}", out.status, last_line(&out.stderr))));
        }
        let line = out.stdout.trim();
        let Some(v) = line.strip_prefix("ok ") else {
            return Err(Error::other(format!("this Java cannot run BD-J: {}", last_line(&out.stderr))));
        };
        self.version = v.to_string();
        Ok(self.version.clone())
    }

    /// Says which of the named Java library classes the sandbox would not let a disc link. The
    /// list lives in the runtime, so Java answers.
    pub fn refused(&self, cache_dir: &Path, names: &[String]) -> Result<Vec<String>> {
        let jar = write_runtime(cache_dir)?;
        let mut cmd = Command::new(&self.path);
        cmd.args(jvm_args(&jar)).args(["witty.bdj.Main", ".", ".", ".", "refused"]);
        let input = format!("{}\n", names.join("\n")).into_bytes();
        let out = run_capture(cmd, Some(input), Duration::from_secs(30))?;
        if !out.ok {
            return Err(Error::other(format!("Java stopped: {}", out.status)));
        }
        Ok(out.stdout.lines().filter_map(|l| l.trim().strip_prefix("refused ").map(str::to_string)).collect())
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
pub(crate) fn jvm_args(jar: &Path) -> Vec<String> {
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
        "-Djava.awt.headless=true",
        "-Dfile.encoding=UTF-8",
        "-Djavax.xml.accessExternalDTD=",
        "-Djavax.xml.accessExternalSchema=",
        "-cp",
    ]
    .iter()
    .map(|s| s.to_string())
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

/// Runs a program to its end, within `limit`, feeding it `input`. A program that hangs is killed.
pub(crate) fn run_capture(mut cmd: Command, input: Option<Vec<u8>>, limit: Duration) -> Result<Captured> {
    proc::hide(&mut cmd);
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&data);
        });
    }
    fn drain(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.by_ref().take(16 << 20).read_to_end(&mut b);
            b
        })
    }
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let end = Instant::now() + limit;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= end {
            proc::kill_tree(&mut child);
            let _ = child.wait();
            return Err(Error::other("it did not answer in time"));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
        h.and_then(|h| h.join().ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    };
    Ok(Captured { ok: status.success(), status: status.to_string(), stdout: text(out), stderr: text(err) })
}
