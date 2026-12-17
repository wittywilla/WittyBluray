// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go bluray_test.go: the command decoder, a run of a program, and the parsers against a real
//! unencrypted disc when `WMS_TEST_BD` names one.

use crate::bytes::ticks45;
use crate::mobj::Command;
use crate::nav::{Nav, NavOptions, StepKind};
use crate::open::open;
use crate::vm::{Effects, PSR_ANGLE, PSR_AUDIO, PSR_IG_STREAM, PSR_PG, RegisterOptions, Registers, ResultKind, RunOptions};
use std::sync::Arc;

fn c(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

#[test]
fn decode() {
    let cases = [
        (c(0x3180_000a, 1, 0), "SET_OUTPUT_MODE 1"),
        (c(0x4840_0200, 0xffe, 3), "EQ GPR4094, 3"),
        (c(0x2081_0000, 8, 0), "GOTO 8"),
        (c(0x2280_0000, 2, 0), "PLAY_PL 2"),
        (c(0x4282_0000, 3, 0xfff), "PLAY_PL_PM 3, GPR4095"),
        (c(0x5040_0001, 0xec, 1), "MOVE GPR236, 1"),
        (c(0x5000_0001, 1, 0x8000_0001), "MOVE GPR1, PSR1"),
        (c(0x2181_0000, 0, 0), "JUMP_TITLE 0"),
        (c(0x5180_0001, 0x8001, 0), "SET_STREAM 32769, GPR0"),
        (c(0x0000_0000, 0, 0), "NOP"),
    ];
    for (cmd, want) in cases {
        assert_eq!(crate::vm::decode(cmd).to_string(), want, "{:08x}", cmd.op);
    }
}

#[test]
fn run() {
    // A program like a disc's: branch on a register, play, loop.
    let cmds = [
        c(0x5040_0001, 10, 3),  // MOVE GPR10, 3
        c(0x4840_0200, 10, 3),  // EQ GPR10, 3
        c(0x2081_0000, 4, 0),   // GOTO 4
        c(0x2280_0000, 99, 0),  // PLAY_PL 99 (skipped)
        c(0x5040_0001, 11, 7),  // MOVE GPR11, 7
        c(0x5040_0003, 11, 5),  // ADD GPR11, 5
        c(0x4840_0700, 11, 20), // LT GPR11, 20
        c(0x42c1_0000, 7, 2),   // PLAY_PL_PI 7, 2
        c(0x2181_0000, 0, 0),   // JUMP_TITLE 0
    ];
    let mut r = Registers::new(&RegisterOptions::default());
    let res = r.run(&cmds, 0, RunOptions::default(), None);
    assert!(res.kind == ResultKind::Play && res.playlist == 7 && res.item == 2 && res.pc == 8, "got {res:?}");
    assert_eq!(r.gpr[11], 12, "GPR11");
    let res = r.run(&cmds, res.pc, RunOptions::default(), None);
    assert!(res.kind == ResultKind::JumpTitle && res.title == 0, "got {res:?}");
    // A program that never plays anything stops instead of hanging.
    let looping = [c(0x2081_0000, 0, 0)];
    let res = r.run(&looping, 0, RunOptions { max_steps: 100, ..Default::default() }, None);
    assert_eq!(res.kind, ResultKind::Error, "loop: got {res:?}");
    // PSRs cannot be written by SET commands, only by SET_SYSTEM.
    r.run(&[c(0x5040_0001, 0x8000_0001, 5)], 0, RunOptions::default(), None);
    assert_eq!(r.psr[PSR_AUDIO], 0xff, "a MOVE changed a PSR");
    let mut fx = Effects::default();
    r.run(&[c(0x51c0_0001, 0x8005_0000 | 0x8000 | 0x4000 | 2, 0x8003_0000 | 0x8000 | 1)], 0, RunOptions::default(), Some(&mut fx));
    // SET_BUTTON_PAGE with register operands: the flags come from the operand, the button and
    // page numbers from the named registers (a chapter page chosen from the current chapter).
    r.gpr[10] = 7;
    r.gpr[11] = 3;
    let mut bp = Effects::default();
    r.run(&[c(0x5100_0003, 0x8000_000a, 0x8000_000b)], 0, RunOptions::default(), Some(&mut bp));
    let p = bp.button_page.as_ref();
    assert!(p.is_some_and(|p| p.set_button && p.button == 7 && p.set_page && p.page == 3), "SET_BUTTON_PAGE from registers: {p:?}");
    assert!(
        r.psr[PSR_AUDIO] == 5
            && r.psr[PSR_PG] & 0xfff == 2
            && r.psr[PSR_PG] >> 31 == 1
            && r.psr[PSR_IG_STREAM] == 3
            && r.psr[PSR_ANGLE] == 1
            && fx.stream_change,
        "SET_STREAM: audio {} pg {:#x} ig {} angle {}",
        r.psr[PSR_AUDIO],
        r.psr[PSR_PG],
        r.psr[PSR_IG_STREAM],
        r.psr[PSR_ANGLE]
    );
}

/// Checks the parsers against an unencrypted Blu-ray when `WMS_TEST_BD` points at an image or a
/// BDMV folder (does nothing otherwise).
#[test]
fn real_disc() {
    let Ok(p) = std::env::var("WMS_TEST_BD") else {
        eprintln!("set WMS_TEST_BD to an unencrypted Blu-ray image or folder");
        return;
    };
    let d = open(&p).expect("open the disc");
    assert!(!d.encrypted, "the test disc is reported as encrypted");
    let main = d.main_playlist();
    assert!(main.is_some_and(|m| d.playlist_duration(m) >= 60.0), "no main playlist");
    let main = main.expect("a main playlist");
    for c in d.clips.values() {
        let ext = match d.clip_extents(&c.name) {
            Ok(e) => e,
            Err(e) => {
                panic!("clip {}: {e}", c.name);
            }
        };
        let size: i64 = ext.iter().map(|e| e.length).sum();
        assert_eq!(size, c.size(), "clip {}: {size} bytes in the image, {} packets in its clip information", c.name, c.packets);
        for m in &c.ep_maps {
            for i in 1..m.entries.len() {
                let (a, b) = (&m.entries[i - 1], &m.entries[i]);
                assert!(
                    b.pts >= a.pts && b.spn > a.spn,
                    "clip {} PID {:#x}: entry {i} ({}, {}) after ({}, {}) is out of order",
                    c.name,
                    m.pid,
                    b.pts,
                    b.spn,
                    a.pts,
                    a.spn
                );
                assert!(b.spn < c.packets, "clip {}: entry {i} packet {} is past the end ({})", c.name, b.spn, c.packets);
            }
        }
    }
    // The main feature starts at its first play item's IN time.
    let it = &main.items[0];
    let c = d.clip(&it.clip).expect("main clip missing");
    let e = c.spn_at(c.video_pid(), it.in_);
    assert!(e.as_ref().is_some_and(|e| e.pts <= it.in_ && ticks45(it.in_ - e.pts) <= 10.0), "entry point for IN {}: {e:?}", it.in_);
    // A navigator run reaches a playlist.
    let main = main.clone();
    let mut nav = Nav::new(Arc::new(d), NavOptions::default());
    let mut st = nav.start();
    for _ in 0..10 {
        if !(st.kind == StepKind::Play && st.playlist.as_ref().is_some_and(|p| !Arc::ptr_eq(p, &main)) && !st.menu) {
            break;
        }
        st = nav.playlist_ended();
    }
    assert_eq!(st.kind, StepKind::Play, "first play did not reach a playlist: {st:?}");
}
