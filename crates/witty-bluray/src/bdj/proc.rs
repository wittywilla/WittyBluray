// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting Java and ending it with whatever it started, without `unsafe`.
//!
//! There is no namespace confinement here: in API 7 the host's sandbox confines what a module
//! starts, so the Linux-only `confine` of the Go engine is dropped (see docs/port-map/bdj.md).

use std::process::{Child, Command};

/// Keeps a console window from appearing for the Java process. It keeps normal priority: Windows
/// gives a lower one almost nothing while anything else is busy, so a menu with moving video would
/// stall whenever a transcode runs. The limits deal with a disc that spins.
pub(crate) fn hide(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// The command that starts Java: slightly niced where `nice` exists, so a disc's code gives way
/// to the host's other work. `nice` replaces itself with Java, so the process is the same one. On
/// Unix it leads a process group of its own, which ending it takes down whole.
pub(crate) fn java_command(path: &std::path::Path, args: &[String]) -> Command {
    let mut cmd = if cfg!(unix)
        && let Some(nice) = super::look_path("nice")
    {
        let mut c = Command::new(nice);
        c.args(["-n", "5"]).arg(path);
        c
    } else {
        Command::new(path)
    };
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    hide(&mut cmd);
    cmd
}

/// Ends a process and what it started: the process group on Unix, the process tree on Windows.
pub(crate) fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid, "/T", "/F"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        hide(&mut c);
        let _ = c.status();
    }
    let _ = pid;
    let _ = child.kill();
}

/// What Java needs and nothing else: a disc's code never sees the host's environment anyway, and
/// this keeps secrets out of the process too.
pub(crate) fn minimal_env() -> Vec<(String, std::ffi::OsString)> {
    ["PATH", "SystemRoot", "TEMP", "TMP", "HOME", "LANG", "LD_LIBRARY_PATH", "FONTCONFIG_PATH", "FONTCONFIG_FILE"]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(|v| (k.to_string(), v)))
        .collect()
}
