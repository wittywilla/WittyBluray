// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `bdj/confine_linux_test.go`, and what else the namespaces promise: the process a disc's code runs in
//! has no network beyond a loopback of its own, no shared IPC, and only the server's own id mapped. Linux only; skipped (with a line saying so) where unprivileged user namespaces are
//! refused, unless WITTY_REQUIRE_NAMESPACES is set, as on CI.

use std::net::TcpListener;
use std::process::Command;

use crate::bdj::confine::{confine, linux};

fn allowed() -> bool {
    if linux::allowed() {
        return true;
    }
    assert!(std::env::var_os("WITTY_REQUIRE_NAMESPACES").is_none(), "user namespaces are refused here, and the run requires them");
    eprintln!("skipped: user namespaces aren't allowed here");
    false
}

fn confined_sh(script: &str) -> String {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script]);
    assert!(confine(&mut cmd), "namespaces are allowed, and weren't used");
    let out = cmd.output().expect("the confined shell runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// TestConfinedHasNoNetwork: what runs a disc's code has no network beyond a loopback of its own, so even a
// way out of the runtime couldn't reach the server, the home network or the internet.
#[test]
fn confined_has_no_network() {
    if !allowed() {
        return;
    }
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let out = confined_sh("cat /proc/net/dev; echo ==; cat /proc/net/tcp");
    let (dev, tcp) = out.split_once("==").unwrap();
    for line in dev.lines().skip(2) {
        if let Some((name, _)) = line.trim().split_once(':') {
            assert_eq!(name, "lo", "the confined process sees the network interface {name:?}");
        }
    }
    // The listener above is in the server's network: the confined process can't see it.
    let port = format!(":{:04X} ", l.local_addr().unwrap().port());
    assert!(!tcp.contains(&port), "the confined process sees the server's own sockets");
}

/// Its own IPC and network namespaces (not the server's), and a user namespace that maps only the server's
/// own ids, with setgroups refused.
#[test]
fn confined_has_its_own_ipc_and_user() {
    if !allowed() {
        return;
    }
    let ns = |n: &str| std::fs::read_link(format!("/proc/self/ns/{n}")).unwrap().display().to_string();
    let out = confined_sh(
        "readlink /proc/self/ns/ipc; readlink /proc/self/ns/net; readlink /proc/self/ns/user; \
         cat /proc/self/uid_map /proc/self/gid_map /proc/self/setgroups",
    );
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_ne!(lines[0], ns("ipc"), "the server's IPC namespace");
    assert_ne!(lines[1], ns("net"), "the server's network namespace");
    assert_ne!(lines[2], ns("user"), "the server's user namespace");
    // The server's own ids, from /proc.
    let me = std::fs::read_to_string("/proc/self/status").unwrap();
    let id = |key: &str| me.lines().find(|l| l.starts_with(key)).unwrap().split_whitespace().nth(1).unwrap().to_string();
    let (uid, gid) = (id("Uid:"), id("Gid:"));
    let map = |l: &str| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(map(lines[3]), [uid.clone(), uid, "1".into()], "only the server's user is mapped");
    assert_eq!(map(lines[4]), [gid.clone(), gid, "1".into()], "only the server's group is mapped");
    assert_eq!(lines[5], "deny", "the process can't take on other groups");
}
