// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting Java and ending it with whatever it started. On Linux it is confined in namespaces of its
//! own where the system allows them (see `confine`).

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
    super::confine::confine(&mut cmd);
    hide(&mut cmd);
    cmd
}

/// Ends a process and what it started: on Unix its process group. On Windows it is ended at once
/// (TerminateProcess), as 0.9 did: the runtime lets a disc start no process, so there is no tree, and
/// `taskkill /T` took seconds on a loaded runner.
pub(crate) fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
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
