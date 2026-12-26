// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting Java in its box (see `confine`) and ending it with whatever it started.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use super::confine::{self, Places};
use super::handed::Starter;

/// Java's process, however it was started. Dropping it ends it.
pub(crate) enum Process {
    /// Started the usual way: in the box where a command can say so.
    Plain(Child),
    /// Started in Windows' box, which has a way of its own.
    #[cfg(windows)]
    Boxed {
        program: witty_sandbox::Sandboxed,
        /// The disc's storage, taken back from the box at the end.
        store: std::path::PathBuf,
    },
    /// Started by the server, in a room (see `room`).
    Room(super::room::InRoom),
    /// Started by a program outside this one's box (see `handed`).
    Handed(Arc<dyn Starter>, String),
}

/// How a process ended.
pub(crate) struct Ended {
    pub ok: bool,
    pub text: String,
}

impl From<std::process::ExitStatus> for Ended {
    fn from(s: std::process::ExitStatus) -> Self {
        Ended { ok: s.success(), text: s.to_string() }
    }
}

/// A process and the ends of its pipes.
pub(crate) struct Started {
    pub process: Process,
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
}

/// Starts Java in its box, in its temporary folder. `memory` is what the system holds it to where it can (Windows);
/// elsewhere the watch does (`limits`).
pub(crate) fn start(java: &Path, args: &[String], places: &Places, memory: Option<u64>) -> io::Result<Started> {
    // The one place this program starts Java itself: without the whole box round it, it isn't, whatever asked.
    if !super::here::may_start() {
        return Err(io::Error::other(super::CANT_RUN));
    }
    #[cfg(windows)]
    if let Some(sandbox) = confine::sys::sandbox(java, places, memory)? {
        let ((in_read, stdin), (stdout, out_write), (stderr, err_write)) = (io::pipe()?, io::pipe()?, io::pipe()?);
        let launch = witty_sandbox::Launch {
            program: java.to_path_buf(),
            args: args.iter().map(Into::into).collect(),
            env: minimal_env(&places.temp).into_iter().map(|(k, v)| (k.into(), v)).collect(),
            dir: Some(places.temp.clone()),
        };
        let given = witty_sandbox::Stdio { stdin: Some(in_read.into()), stdout: Some(out_write.into()), stderr: Some(err_write.into()) };
        let program = sandbox.spawn(&launch, given)?;
        if !confine::sys::is_boxed(program.pid()) {
            let _ = program.kill();
            confine::sys::withdraw(&places.store);
            return Err(io::Error::other("the program did not start in its box"));
        }
        return Ok(Started {
            process: Process::Boxed { program, store: places.store.clone() },
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
        });
    }
    #[cfg(not(windows))]
    let _ = memory;
    #[cfg(windows)]
    let mut cmd = Command::new(java);
    #[cfg(not(windows))]
    let mut cmd = confine::sys::command(java, places)?;
    spawn(&mut cmd, args, places)
}

/// The same without the box, for the tests that try the rules inside Java by themselves.
#[cfg(test)]
pub(crate) fn start_without_box(java: &Path, args: &[String], places: &Places, _: Option<u64>) -> io::Result<Started> {
    spawn(&mut Command::new(java), args, places)
}

/// The command that starts Java in its box, piped, for a starter that hands the pipes on (see `handed`).
#[cfg(unix)]
pub(crate) fn command(java: &Path, args: &[String], places: &Places) -> io::Result<Command> {
    if !super::here::may_start() {
        return Err(io::Error::other(super::CANT_RUN));
    }
    let mut cmd = confine::sys::command(java, places)?;
    ready(&mut cmd, args, places);
    Ok(cmd)
}

/// Arguments, folder, environment and pipes: all a command for Java has besides its box.
pub(crate) fn ready(cmd: &mut Command, args: &[String], places: &Places) {
    cmd.args(args).current_dir(&places.temp).env_clear().envs(minimal_env(&places.temp));
    #[cfg(target_os = "linux")]
    cmd.envs(confine::sys::environment(places));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    hide(cmd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
}

fn spawn(cmd: &mut Command, args: &[String], places: &Places) -> io::Result<Started> {
    ready(cmd, args, places);
    // A program started while another's pipes can be inherited would get them too.
    #[cfg(windows)]
    let alone = witty_sandbox::starting();
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    drop(alone);
    match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
        (Some(i), Some(o), Some(e)) => {
            Ok(Started { process: Process::Plain(child), stdin: Box::new(i), stdout: Box::new(o), stderr: Box::new(e) })
        }
        _ => Err(io::Error::other("no pipes to the runtime")),
    }
}

impl Process {
    /// Its number; 0 for one in a room, whose number nobody is told.
    pub(crate) fn id(&self) -> u32 {
        match self {
            Process::Plain(c) => c.id(),
            #[cfg(windows)]
            Process::Boxed { program, .. } => program.pid(),
            Process::Room(_) | Process::Handed(..) => 0,
        }
    }

    /// How it ended, if it has.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<Ended>> {
        match self {
            Process::Plain(c) => Ok(c.try_wait()?.map(Ended::from)),
            #[cfg(windows)]
            Process::Boxed { program, .. } => {
                Ok(program.wait(Some(Duration::ZERO))?.map(|c| Ended { ok: c == 0, text: format!("exit code: {c}") }))
            }
            Process::Room(r) => r.try_wait(),
            Process::Handed(s, session) => Ok(s.over(session).map(|o| Ended { ok: o.ok, text: o.text })),
        }
    }

    /// Ends it with what it started, and says how it ended. On Unix that is its process group. On Windows a process in
    /// the box ends with its job, and one outside it alone: the runtime lets a disc start no process, so there is no
    /// tree, and `taskkill /T` takes seconds on a loaded machine.
    pub(crate) fn end(&mut self) -> io::Result<Ended> {
        self.kill();
        match self {
            Process::Plain(c) => c.wait().map(Ended::from),
            #[cfg(windows)]
            Process::Boxed { program, .. } => {
                let code = program.wait(Some(Duration::from_secs(10)))?;
                code.map(|c| Ended { ok: c == 0, text: format!("exit code: {c}") }).ok_or_else(|| io::Error::other("it did not end"))
            }
            Process::Room(r) => r.end(),
            Process::Handed(s, session) => {
                let until = std::time::Instant::now() + Duration::from_secs(10);
                while std::time::Instant::now() < until {
                    if let Some(o) = s.over(session) {
                        return Ok(Ended { ok: o.ok, text: o.text });
                    }
                    std::thread::sleep(LOOK);
                }
                Err(io::Error::other("it did not end"))
            }
        }
    }

    fn kill(&mut self) {
        match self {
            Process::Plain(c) => {
                // Only while it hasn't been waited for: after that its number may be another's.
                #[cfg(unix)]
                if matches!(c.try_wait(), Ok(None))
                    && let Some(group) = i32::try_from(c.id()).ok().and_then(rustix::process::Pid::from_raw)
                {
                    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
                }
                let _ = c.kill();
            }
            #[cfg(windows)]
            Process::Boxed { program, .. } => {
                let _ = program.kill();
            }
            Process::Room(_) => {} // `end` asks for it
            Process::Handed(s, session) => s.stop(session),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.try_wait(), Ok(Some(_))) {
            let _ = self.end();
        }
        #[cfg(windows)]
        if let Process::Boxed { store, .. } = self {
            confine::sys::withdraw(store);
        }
    }
}

/// Keeps a console window from appearing for the Java process. It keeps normal priority: Windows
/// gives a lower one almost nothing while anything else is busy, so a menu with moving video would
/// stall whenever a transcode runs. The limits deal with a disc that spins.
fn hide(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Nothing of this program's own environment, but the one word no program starts without on Windows. Its home and
/// temporary folders are the session's.
fn minimal_env(temp: &Path) -> Vec<(String, std::ffi::OsString)> {
    let root = std::env::var_os("SystemRoot").filter(|_| cfg!(windows));
    let mut env: Vec<(String, std::ffi::OsString)> = root.map(|v| ("SystemRoot".to_string(), v)).into_iter().collect();
    env.extend(["HOME", "TMPDIR", "TEMP", "TMP"].map(|k| (k.to_string(), temp.as_os_str().to_owned())));
    env
}

/// How long to sleep between looks at a process.
pub(crate) const LOOK: Duration = Duration::from_millis(10);
