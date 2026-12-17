// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `quirks_test.go`: the VM, sound, text subtitle, menu and subtitle-window tests that need no
//! disc. Helpers `be16`, `be32` and `cat` are copied from the Go file's synthetic builders.

use crate::graphics::{ColorMatrix, CompObject, Object, Palette, Window, matrix_for, y_cr_cb_a};
use crate::ig::Menu;
use crate::mobj::Command;
use crate::pg::compose;
use crate::sound::parse_sounds;
use crate::textst::{decode_text, parse_dialog, parse_dialog_style};
use crate::vm::*;
use std::collections::HashMap;

fn be16(v: usize) -> Vec<u8> {
    vec![(v >> 8) as u8, v as u8]
}

fn be32(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn c(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

fn jump_title(n: u32) -> Command {
    c(0x21810000, n, 0)
}

fn mv(gpr: u32, v: u32) -> Command {
    c(0x50400001, gpr, v)
}

fn regs() -> Registers {
    Registers::new(&RegisterOptions::default())
}

#[test]
fn arithmetic_edges() {
    let run = |op: u32, a: u32, b: u32| {
        let mut r = regs();
        r.gpr[1] = a;
        r.run(&[c(0x50400000 | op, 1, b)], 0, RunOptions::default(), None);
        r.gpr[1]
    };
    let cases: [(&str, u32, u32, u32, u32); 7] = [
        ("add saturates", 3, 0xfffffff0, 0x100, 0xffffffff),
        ("sub stops at zero", 4, 3, 5, 0),
        ("mul saturates", 5, 0x10000, 0x10000, 0xffffffff),
        ("div by zero", 6, 9, 0, 0xffffffff),
        ("mod by zero", 7, 9, 0, 0xffffffff),
        ("bit set out of range", 12, 1, 40, 1),
        ("shift out of range", 14, 1, 40, 0),
    ];
    for (name, op, a, b, out) in cases {
        assert_eq!(run(op, a, b), out, "{name}");
    }
    // RND is 1..n.
    let mut r = regs();
    r.rand = Some(std::sync::Arc::new(|| 0.999));
    r.run(&[c(0x50400008, 1, 6)], 0, RunOptions::default(), None);
    assert_eq!(r.gpr[1], 6, "RND");
    // A bit compare is true for a bit of the first operand the second lacks.
    r.gpr[1] = 6;
    let res = r.run(&[c(0x48400100, 1, 2), jump_title(7), jump_title(8)], 0, RunOptions::default(), None);
    assert_eq!(res.title, 7, "BC 6,2 should be true");
    let res = r.run(&[c(0x48400100, 1, 6), jump_title(7), jump_title(8)], 0, RunOptions::default(), None);
    assert_eq!(res.title, 8, "BC 6,6 should be false");
    // A register reference with stray bits is no register.
    r.gpr[1] = 5;
    r.run(&[c(0x50000001, 2, 0x00100001)], 0, RunOptions::default(), None);
    assert_eq!(r.gpr[2], 0, "stray reference read");
}

#[test]
fn register_defaults() {
    let mut r = regs();
    let want: [(usize, u32); 9] = [
        (PSR_AUDIO, 0xff),
        (PSR_PG, 0x0fff0fff),
        (PSR_BUTTON, 0xffff),
        (PSR_STYLE, 0xff),
        (PSR_SECONDARY, 0xffff),
        (PSR_AUDIO_CAP, 0xaaaa),
        (PSR_VIDEO_CAP, 3),
        (PSR_PROFILE, 0x00030200),
        (48, 0xffffffff),
    ];
    for (k, v) in want {
        assert_eq!(r.psr[k], v, "PSR{k}");
    }
    let s = Registers::new(&RegisterOptions { stereo_3d: true, ..Default::default() });
    assert!(s.psr[PSR_PROFILE] == PROFILE_5V24 && s.psr[PSR_OUTPUT_PREF] == 1, "3D: {:#x}", s.psr[PSR_PROFILE]);
    let u = Registers::new(&RegisterOptions { uhd: true, ..Default::default() });
    assert!(u.psr[PSR_PROFILE] == PROFILE_6V30 && u.psr[PSR_UHD_CAP] != 0, "UHD: {:#x}", u.psr[PSR_PROFILE]);
    // 3D output only on a 3D player.
    let mut fx = Effects::default();
    r.run(&[c(0x3180000a, 1, 0)], 0, RunOptions::default(), Some(&mut fx));
    assert!(r.psr[PSR_STEREO_STATUS] == 0 && fx.output_mode_3d.is_none(), "a 2D player turned on 3D output");
    let mut s = Registers::new(&RegisterOptions { stereo_3d: true, ..Default::default() });
    s.run(&[c(0x3180000a, 1, 0)], 0, RunOptions::default(), Some(&mut fx));
    assert_eq!(s.psr[PSR_STEREO_STATUS], 1, "a 3D player did not turn on 3D output");
}

#[test]
fn system_commands() {
    let mut r = regs();
    let mut fx = Effects::default();
    let o = RunOptions::default();
    // SET_NV_TIMER: object first, seconds second.
    r.run(&[c(0x51c00002, 4, 30)], 0, o, Some(&mut fx));
    let t = fx.nav_timer.unwrap_or_else(|| panic!("no timer"));
    assert!(t.object == 4 && t.seconds == 30 && r.psr[PSR_NAV_TIMER] == 30, "timer {t:?}");
    fx = Effects::default();
    r.run(&[c(0x51c00002, 4, 301)], 0, o, Some(&mut fx));
    assert!(fx.nav_timer.is_none(), "a timer over 300 seconds is ignored");
    r.run(&[c(0x51c00002, 4, 0)], 0, o, Some(&mut fx));
    assert!(fx.nav_timer_off && r.psr[PSR_NAV_TIMER] == 0, "0 cancels the timer");
    // The high bit of a set option counts: 0x10 is not SET_STREAM's 0x00.
    assert_eq!(decode(c(0x51c00011, 0, 0)).opt, 0x11);
    // SET_STREAM leaves the display flag alone when it does not set subtitles, and SET_SEC_STREAM
    // fills its own half of the registers.
    let mut r = regs();
    r.run(&[c(0x51c00001, 0x8000 | 0x4000 | 3, 0)], 0, o, None);
    r.run(&[c(0x51c00001, 0x80020000, 0)], 0, o, None);
    assert!(
        r.psr[PSR_PG] & 0xfff == 3 && r.psr[PSR_PG] >> 31 == 1 && r.psr[PSR_AUDIO] == 2 && (r.psr[PSR_PG] >> 16) & 0xfff == 0xfff,
        "SET_STREAM: pg {:#x} audio {}",
        r.psr[PSR_PG],
        r.psr[PSR_AUDIO]
    );
    r.run(&[c(0x51c00006, 0x80000005 | 0x40000000, 0x80070000 | 0x8000 | 2)], 0, o, None);
    let v = r.psr[PSR_SECONDARY];
    assert!(v & 0xff == 7 && (v >> 8) & 0xff == 5 && v >> 31 == 1, "SET_SEC_STREAM {v:#x}");
    assert_eq!((r.psr[PSR_PG] >> 16) & 0xfff, 2, "PiP subtitles {:#x}", r.psr[PSR_PG]);
    // In a button, changing the page ends the commands; in a movie object it only writes the
    // registers.
    let cmds = [c(0x51c00003, 0x80000002, 0x80000001), mv(1, 9)];
    let mut r = regs();
    let mut fx = Effects::default();
    r.run(&cmds, 0, RunOptions { button: true, ..Default::default() }, Some(&mut fx));
    assert!(r.gpr[1] == 0 && fx.button_page.is_some() && r.psr[PSR_BUTTON] == 2 && r.psr[PSR_PAGE] == 1, "button: GPR1 {}", r.gpr[1]);
    let mut r = regs();
    r.run(&cmds, 0, o, None);
    assert_eq!(r.gpr[1], 9, "movie object stopped at SET_BUTTON_PAGE");
    // LINK and TERMINATE mean nothing outside a button.
    let res = r.run(&[c(0x22830000, 0, 0), jump_title(3)], 0, o, None);
    assert_eq!(res.kind, ResultKind::JumpTitle, "TERMINATE_PL in a movie object: {res:?}");
}

#[test]
fn sounds() {
    let mut b = vec![0u8; 40];
    b[..8].copy_from_slice(b"BCLK0200");
    b[8..12].copy_from_slice(&66u32.to_be_bytes());
    b.extend_from_slice(&[0, 0, 0, 26, 0, 2]);
    b.extend(cat(&[&[0x31, 0x10], &be32(0), &be32(4)]));
    b.extend(cat(&[&[0x11, 0x10], &be32(4), &be32(2)]));
    b.extend_from_slice(&[0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]);
    let s = parse_sounds(&b).unwrap();
    assert!(s.clips.len() == 2 && s.clips[0].channels == 2 && s.clips[1].channels == 1, "{:?}", s.clips);
    let w = s.wav(0).expect("a WAV");
    assert!(&w[..4] == b"RIFF" && w.len() == 48 && w[44] == 0x34 && w[45] == 0x12 && w[22] == 2, "WAV {w:?}");
    assert!(s.wav(9).is_none(), "no such sound");
}

#[test]
fn text_subtitles() {
    // The style segment: one region style and a palette.
    let mut st = vec![0x80, 0, 1, 0];
    st.push(1);
    st.extend(cat(&[&be16(100), &be16(900), &be16(1720), &be16(150)]));
    st.extend_from_slice(&[2, 0]);
    st.extend(cat(&[&be16(0), &be16(0), &be16(1720), &be16(150)]));
    st.extend_from_slice(&[1, 2, 3, 0, 0, 2, 40, 3, 4, 1]);
    st.extend(be16(10));
    st.extend_from_slice(&[3, 235, 128, 128, 255]);
    st.extend_from_slice(&[4, 16, 128, 128, 255]);
    let (styles, _) = parse_dialog_style(&st);
    assert!(
        styles.len() == 1
            && styles[0].x == 100
            && styles[0].y == 900
            && styles[0].h_align == 2
            && styles[0].v_align == 3
            && styles[0].italic
            && styles[0].font_size == 40
            && styles[0].color.r == 255
            && styles[0].outline_color.r == 0,
        "style {styles:?}"
    );
    // A dialog: forced, two lines, with a font change between them.
    let inline = cat(&[&[0x1b, 1, 5], b"Hello", &[0x1b, 4, 1, 50], &[0x1b, 0x0a, 0], &[0x1b, 1, 5], b"there"]);
    let mut dl = vec![0, 0, 1, 0x5f, 0x90];
    dl.extend_from_slice(&[0, 0, 2, 0xbf, 0x20]);
    dl.extend_from_slice(&[0, 1]);
    dl.extend_from_slice(&[0x40, 1]);
    dl.extend(be16(inline.len()));
    dl.extend(&inline);
    let pal = Palette::default();
    let cues = parse_dialog(&dl, &styles, &pal, 1);
    assert!(
        cues.len() == 1
            && cues[0].text == "Hello\nthere"
            && cues[0].forced
            && cues[0].start == 45000
            && cues[0].end == 90000
            && cues[0].style.x == 100,
        "cue {cues:?}"
    );
    // UTF-16 text, and a coding the engine has no table for.
    assert_eq!(decode_text(&[0, b'H', 0, b'i'], 2), "Hi", "UTF-16");
    assert_eq!(decode_text(&[0x82, 0xa0], 3), "", "Shift-JIS");
}

#[test]
fn menu_timeouts() {
    // An in-mux menu: selection ends at 5 s, composition at 9 s.
    let pts = |sec: u64| {
        let v = sec * 90000;
        vec![((v >> 32) & 1) as u8, (v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]
    };
    let mut b = vec![0, 0, 0];
    b.push(0x40); // pop-up, in-mux
    b.extend(pts(9));
    b.extend(pts(5));
    b.extend_from_slice(&[0, 0x2b, 0xf2, 0]); // user timeout: 32 s
    b.pop();
    b.push(0); // no pages
    let mut m = Menu::default();
    m.parse_ic(&b).unwrap();
    assert!(m.popup && m.timeout == 9.0 && m.selection_timeout == 5.0, "{m:?}");
}

#[test]
fn pg_windows_and_forced() {
    let pic = Object { id: 1, width: 10, height: 4, pixels: vec![1; 40] };
    let mut pics = HashMap::new();
    pics.insert(1, pic);
    pics.insert(2, Object { id: 2, width: 2, height: 2, pixels: vec![1, 1, 1, 1] });
    let mut pal = Palette::default();
    pal[1].a = 255;
    pal[1].r = 200;
    let obj = |o: CompObject| vec![o];
    // A window narrower than the picture cuts it.
    let sub = compose(
        &obj(CompObject { object: 1, window: 0, x: 100, y: 100, ..Default::default() }),
        &[Window { id: 0, x: 103, y: 100, w: 4, h: 4 }],
        &pal,
        &pics,
        1920,
        1080,
    );
    let sub = sub.expect("window");
    assert!(sub.x == 103 && sub.image.rect.dx() == 4 && sub.image.pix[3] == 255, "window: {sub:?}");
    // An object off the frame's edge is cut there.
    let sub = compose(&obj(CompObject { object: 1, x: 1915, y: 0, ..Default::default() }), &[], &pal, &pics, 1920, 1080);
    assert!(sub.as_ref().is_some_and(|s| s.image.rect.dx() == 5), "edge: {sub:?}");
    // Palette colours follow the picture's size.
    let hd = y_cr_cb_a(100, 200, 100, 255, ColorMatrix::M709);
    let uhd = y_cr_cb_a(100, 200, 100, 255, ColorMatrix::M2020);
    assert!(
        hd.r != uhd.r
            && matrix_for(2160) == ColorMatrix::M2020
            && matrix_for(1080) == ColorMatrix::M709
            && matrix_for(576) == ColorMatrix::M601,
        "matrices: {hd:?} {uhd:?}"
    );
}
