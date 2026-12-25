// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Java started by one program and heard by another. Where the program that reads a disc is itself in a box that lets
//! no other be put round what it starts (macOS), a program outside starts Java, in the same box and with the same
//! arguments [`Host`](super::Host) gives it, and hands the three pipes over. It never reads or writes them: what a
//! disc says is heard by the boxed program alone.
//!
//! The boxed program names a session, asks for its end and hears how it ended. Which Java runs, its arguments, the
//! folders it has, its environment and its limits are the starter's, and no word of the boxed program's chooses any.

use std::fs::File;
use std::io;

/// The ends of a started Java's pipes, for the program that hears it.
#[derive(Debug)]
pub struct Pipes {
    /// What Java reads.
    pub stdin: File,
    /// What it says.
    pub stdout: File,
    /// What it complains.
    pub stderr: File,
}

/// How Java ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Over {
    /// By itself and well.
    pub ok: bool,
    /// How, in a few words.
    pub text: String,
}

/// The starter, as the boxed program asks it.
pub trait Starter: std::fmt::Debug + Send + Sync {
    /// Starts Java for the session whose folder `bdj/sessions/<session>` holds the disc's program.
    fn start(&self, session: &str) -> io::Result<Pipes>;
    /// Ends it.
    fn stop(&self, session: &str);
    /// How it ended, once it has.
    fn over(&self, session: &str) -> Option<Over>;
}

#[cfg(all(unix, test))]
pub(crate) use unix::start_with;
#[cfg(unix)]
pub use unix::{Started, start_for};

#[cfg(unix)]
mod unix {
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use std::time::Instant;

    use super::*;
    use crate::bdj::confine::{OWN, Places};
    use crate::bdj::limits::{self, Watch};
    use crate::bdj::{Java, Limits, jvm_args, keep, link, proc, write_runtime};

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[derive(Debug)]
    struct Shared {
        child: Mutex<Child>,
        why: Mutex<Option<String>>,
        done: AtomicBool,
    }

    impl Shared {
        fn kill(&self) {
            let mut c = lock(&self.child);
            // Only while it hasn't been waited for: after that its number may be another's.
            if matches!(c.try_wait(), Ok(None)) {
                if let Some(group) = i32::try_from(c.id()).ok().and_then(rustix::process::Pid::from_raw) {
                    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
                }
                let _ = c.kill();
            }
        }

        fn over(&self) -> Option<Over> {
            let status = lock(&self.child).try_wait();
            let over = match status {
                Ok(None) => return None,
                Ok(Some(s)) => Over { ok: s.success(), text: s.to_string() },
                Err(e) => Over { ok: false, text: e.to_string() },
            };
            Some(match lock(&self.why).clone() {
                Some(why) => Over { ok: false, text: why },
                None => over,
            })
        }
    }

    /// A Java the starter runs. Dropping it ends it.
    #[derive(Debug)]
    pub struct Started {
        shared: Arc<Shared>,
    }

    impl Started {
        /// Ends it, with what it started.
        pub fn stop(&self) {
            self.shared.kill();
        }

        /// How it ended, once it has.
        pub fn over(&self) -> Option<Over> {
            self.shared.over()
        }

        /// The process's number.
        pub fn pid(&self) -> u32 {
            lock(&self.shared.child).id()
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            self.shared.kill();
            let _ = lock(&self.shared.child).wait();
            self.shared.done.store(true, Ordering::SeqCst);
        }
    }

    /// Whether the folders on the way to a session are plain folders: the boxed program may write below `bdj`, and must
    /// not be able to lead the starter's Java elsewhere with a link of its own making.
    fn plain(data_dir: &Path, work: &Path) -> bool {
        let bdj = data_dir.join("bdj");
        let own = work.join(OWN);
        [bdj.clone(), bdj.join("sessions"), work.to_path_buf(), work.join("vfs"), own.clone(), own.join("tmp"), own.join("store")]
            .iter()
            .all(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir()))
    }

    /// Starts the package's Java for a session: the starter's side. `data_dir` is the folder the session's program is
    /// under (`bdj/sessions/<session>`), and `runtime_dir` one that only the starter writes, for the platform's jar.
    /// Nothing starts unless the whole box can be put round it.
    pub fn start_for(data_dir: &Path, runtime_dir: &Path, session: &str, limits: Option<Limits>) -> io::Result<(Started, Pipes)> {
        let java = Java::bundled().map_err(io::Error::other)?;
        start_with(&java, data_dir, runtime_dir, session, limits, |p, a, pl| proc::command(p, a, pl))
    }

    pub(crate) fn start_with(
        java: &Java,
        data_dir: &Path,
        runtime_dir: &Path,
        session: &str,
        limits: Option<Limits>,
        boxed: impl FnOnce(&Path, &[String], &Places) -> io::Result<Command>,
    ) -> io::Result<(Started, Pipes)> {
        if !link::session_ok(session) {
            return Err(io::Error::other("no usable session is named"));
        }
        let data_dir = std::fs::canonicalize(data_dir)?;
        let work = data_dir.join("bdj").join("sessions").join(session);
        if !plain(&data_dir, &work) || !work.join("vfs/BDMV").is_dir() {
            return Err(io::Error::other("the disc's program files aren't there"));
        }
        std::fs::create_dir_all(runtime_dir)?;
        let runtime_dir = std::fs::canonicalize(runtime_dir)?;
        if runtime_dir.starts_with(data_dir.join("bdj")) {
            return Err(io::Error::other("the platform's folder is one the disc's side may write"));
        }
        let jar = write_runtime(&runtime_dir).map_err(io::Error::other)?;
        let places = Places::of(jar, &work);
        let mut args = jvm_args(&java.path, &places.jar);
        args.push(format!("-Djava.io.tmpdir={}", places.temp.display()));
        args.push("witty.bdj.Main".to_string());
        args.extend([&places.disc, &places.store, &places.temp].map(|p| p.display().to_string()));
        let mut child = boxed(&java.path, &args, &places)?.spawn()?;
        let (Some(i), Some(o), Some(e)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err(io::Error::other("no pipes to the runtime"));
        };
        let pipes =
            Pipes { stdin: File::from(OwnedFd::from(i)), stdout: File::from(OwnedFd::from(o)), stderr: File::from(OwnedFd::from(e)) };
        let shared = Arc::new(Shared { child: Mutex::new(child), why: Mutex::new(None), done: AtomicBool::new(false) });
        let started = Started { shared: shared.clone() };
        let l = limits.unwrap_or_default();
        let own: PathBuf = work.join(OWN);
        // The watch looks at the process from outside: it reads nothing Java says.
        if !l.every.is_zero() {
            std::thread::Builder::new().name("wmp-bdj-watch".into()).spawn(move || watch(&shared, &l, &own))?;
        }
        Ok((started, pipes))
    }

    fn watch(shared: &Shared, l: &Limits, own: &Path) {
        let mut w = Watch::default();
        let pid = lock(&shared.child).id();
        while !shared.done.load(Ordering::SeqCst) && shared.over().is_none() {
            std::thread::sleep(l.every);
            let why = limits::usage(pid).and_then(|u| w.check(l, Instant::now(), u));
            let why = why.or_else(|| (l.disk > 0 && keep::over(&[own.to_path_buf()], l.disk)).then(|| "it filled its storage".to_string()));
            if let Some(why) = why {
                *lock(&shared.why) = Some(why);
                shared.kill();
                return;
            }
        }
    }
}
