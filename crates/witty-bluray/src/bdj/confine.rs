// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The second wall round a disc's code, outside Java. The first is the runtime's
//! own list of what a disc may link and touch (`tests::attack::sandbox_holds`). If that ever had a hole, the
//! process it got into still has no network to reach (a network namespace of its own, with only a loopback
//! nobody brought up), no other process's System V shared memory or message queues (an IPC namespace), and
//! runs as a user of its own namespace (only the server's own id mapped into it, groups dropped).
//!
//! The walls hold whichever Java it is, the one in the package or one an administrator names: they take nothing
//! away from the files it may read, so the package's own runtime needs no exception, and nothing is let
//! through by its path.
//!
//! It dies with the server without a parent-death signal (`PR_SET_PDEATHSIG`): on Linux that fires when the
//! *thread* that started the child ends, and the module opens discs on worker threads that come and go, so
//! it would kill Java at random. The runtime ends when its stdin closes, which happens when the server goes
//! whichever way it goes, and closing a disc kills Java's whole process group.
//!
//! The namespaces need unprivileged user namespaces, which some containers and distributions refuse, so they
//! are tried once before they are relied on. Where they are refused, Java runs as on macOS, FreeBSD and
//! Windows: its own process group, a minimal environment, the memory, processor and crash limits
//! watched from outside, ending with its stdin, and the runtime's own checks. [`confined`] says which it was.
//! The host's sandbox (designed, not built yet) would add Landlock, seccomp and limits for a module's children, but no network namespace, so this wall is required, not extra.
//!
//! The only `unsafe` in the engine outside the optional libbluray loader is here: what runs in the child
//! between `fork` and `exec` (`pre_exec`), which only calls the async-signal-safe `unshare`, `open`,
//! `write` and `close` on buffers made before the fork.

use std::process::Command;

/// Whether the processes this module starts are in namespaces of their own: `None` until the first is
/// started, and always `Some(false)` off Linux.
pub fn confined() -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        linux::ALLOWED.get().copied()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Some(false)
    }
}

/// Confines a command that will run a disc's code, where the system allows it. Says whether it did.
pub(crate) fn confine(cmd: &mut Command) -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::confine(cmd)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cmd;
        false
    }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(crate) mod linux {
    use std::ffi::CString;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::sync::OnceLock;

    pub(super) static ALLOWED: OnceLock<bool> = OnceLock::new();

    const FLAGS: libc::c_int = libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWIPC;

    /// What the child writes into `/proc/self`: groups refused, then its own ids mapped to the server's.
    struct Maps {
        setgroups: CString,
        uid_map: CString,
        gid_map: CString,
        uid_line: Vec<u8>,
        gid_line: Vec<u8>,
    }

    impl Maps {
        fn new() -> Self {
            // SAFETY: getuid and getgid can't fail and touch no memory.
            let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
            Maps {
                setgroups: CString::new("/proc/self/setgroups").unwrap_or_default(),
                uid_map: CString::new("/proc/self/uid_map").unwrap_or_default(),
                gid_map: CString::new("/proc/self/gid_map").unwrap_or_default(),
                uid_line: format!("{uid} {uid} 1\n").into_bytes(),
                gid_line: format!("{gid} {gid} 1\n").into_bytes(),
            }
        }
    }

    /// Writes all of `data` to `path`, in the child: raw calls only.
    fn put(path: &CString, data: &[u8]) -> std::io::Result<()> {
        // SAFETY: `path` is a valid C string and `data` a live buffer, both made before the fork; open, write
        // and close are async-signal-safe.
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let n = libc::write(fd, data.as_ptr().cast(), data.len());
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            if n != data.len() as isize {
                return Err(if n < 0 { err } else { std::io::Error::from_raw_os_error(libc::EIO) });
            }
        }
        Ok(())
    }

    /// Puts the child in its namespaces, in the child, before `exec`.
    fn enter(m: &Maps) -> std::io::Result<()> {
        // SAFETY: unshare is async-signal-safe and takes no pointers.
        if unsafe { libc::unshare(FLAGS) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        put(&m.setgroups, b"deny")?;
        put(&m.uid_map, &m.uid_line)?;
        put(&m.gid_map, &m.gid_line)
    }

    pub(super) fn confine(cmd: &mut Command) -> bool {
        if !allowed() {
            return false;
        }
        let m = Maps::new();
        // SAFETY: the closure only calls `enter`, which uses raw async-signal-safe calls on `m`, made here.
        unsafe {
            cmd.pre_exec(move || enter(&m));
        }
        true
    }

    /// Starts something small in the namespaces once, since the settings that decide it differ between kernels
    /// and a container's seccomp profile can refuse it regardless. A program that isn't there: nothing runs,
    /// and the error says how far it got. "No such file" comes from exec, after the namespaces were made and
    /// the ids mapped; a refusal to make them comes back as a permission or argument error instead.
    pub(crate) fn allowed() -> bool {
        *ALLOWED.get_or_init(|| {
            let mut probe = Command::new("/nonexistent/wittybluray-namespace-probe");
            probe.env_clear();
            let m = Maps::new();
            // SAFETY: as in `confine`.
            unsafe {
                probe.pre_exec(move || enter(&m));
            }
            match probe.spawn() {
                Ok(mut c) => {
                    let _ = c.kill();
                    let _ = c.wait();
                    true
                }
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
        })
    }
}
