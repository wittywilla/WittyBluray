// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `fuzz_test.go`, the parts that need no disc. Each fuzzer runs its seeds plus mutated inputs
//! from a small fixed-seed xorshift generator, and asserts no panic and the promised limits.
//!
//! Left for later: the index, playlist and clip cases of `FuzzParsers` (and the BD-J case), and
//! `FuzzNav` / `TestNavProgramsCantRecurse` (need `Disc`/`Nav`). `fuzz_vm_run`, `fuzz_graphics`
//! and `fuzz_transfer` are additions: they cover the VM and the stream decoders the Go fuzzers
//! only reached through the parsers.

use crate::graphics::{ColorMatrix, Palette, decode_rle, parse_comp_object, parse_pds, parse_windows};
use crate::ig::{Menu, load_menu};
use crate::mobj::{Command, parse_movie_objects};
use crate::pg::subtitles;
use crate::sound::{Sounds, parse_sounds};
use crate::textst::{parse_dialog, parse_dialog_style, text_subtitles};
use crate::vm::{Effects, RegisterOptions, Registers, ResultKind, RunOptions, decode};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(r: &mut Rng, seed: &[u8]) -> Vec<u8> {
    let mut b = seed.to_vec();
    for _ in 0..=r.below(4) {
        match r.below(5) {
            0 if !b.is_empty() => {
                let i = r.below(b.len());
                b[i] = r.next() as u8;
            }
            1 if !b.is_empty() => {
                let i = r.below(b.len());
                b[i] ^= 1 << r.below(8);
            }
            2 => b.truncate(r.below(b.len() + 1)),
            3 => {
                let i = r.below(b.len() + 1);
                b.insert(i, r.next() as u8);
            }
            _ if b.len() >= 4 => {
                let i = r.below(b.len() - 3);
                b[i..i + 4].copy_from_slice(&0xffff_fff0u32.to_be_bytes());
            }
            _ => {}
        }
    }
    b
}

fn run_fuzz(seeds: &[Vec<u8>], mut f: impl FnMut(&[u8], u8)) {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    for s in seeds {
        f(s, 0);
    }
    for _ in 0..2000 {
        let s = &seeds[r.below(seeds.len())];
        let m = mutate(&mut r, s);
        f(&m, r.next() as u8);
    }
}

#[test]
fn fuzz_parsers() {
    let seeds: Vec<(Vec<u8>, u8)> = vec![
        (b"MOBJ0200\x00\x00\x00\x00".to_vec(), 1),
        (vec![0x16, 0x00, 0x10], 4),
        (vec![0x15, 0x00, 0x05, 0x00, 0x01], 5),
        (b"BCLK0200".to_vec(), 5),
        (vec![0, 0, 1, 0x5f, 0x90, 0, 0, 2, 0xbf, 0x20, 0, 1, 0x40, 1, 0, 0], 5),
        (vec![0, 3, 0, 0, 0, 2, 5, 0, 1, 1, 7], 6),
    ];
    let mut r = Rng(1);
    let mut cases: Vec<(Vec<u8>, u8)> = seeds.clone();
    for _ in 0..2000 {
        let (s, w) = &seeds[r.below(seeds.len())];
        cases.push((mutate(&mut r, s), if r.below(3) == 0 { r.next() as u8 } else { *w }));
    }
    for (b, which) in cases {
        match which % 7 {
            1 => {
                let _ = parse_movie_objects(&b);
            }
            4 => {
                let mut m = Menu::default();
                let _ = m.parse_ic(&b);
            }
            5 => {
                let _ = parse_pds(&b, ColorMatrix::M709);
                if let Ok(s) = parse_sounds(&b) {
                    for i in 0..s.clips.len() {
                        let _ = s.wav(i as i64);
                    }
                }
                let _ = parse_dialog_style(&b);
                let _ = parse_dialog(&b, &[], &Palette::default(), 1);
                let _ = parse_comp_object(&b);
                let _ = parse_windows(&b);
            }
            6 => {
                if let Ok(p) = decode_rle(&b, 64, 64) {
                    assert_eq!(p.len(), 64 * 64);
                }
            }
            _ => {} // index, playlist, clip: the disc port's fuzzers
        }
    }
}

/// Running a disc's programs must always come back, however they are written. (The Go `FuzzNav`
/// runs them through the navigator; this runs the machine itself.)
#[test]
fn fuzz_vm_run() {
    let seed = vec![
        0x21, 0x81, 0, 0, 0, 0, 0xff, 0xff, 0, 0, 0, 0, 0x20, 0x81, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
        0x22, 0x80, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0x21, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    run_fuzz(&[seed], |b, script| {
        let cmds: Vec<Command> = b
            .chunks_exact(12)
            .take(64)
            .map(|c| Command {
                op: u32::from_be_bytes([c[0], c[1], c[2], c[3]]),
                dst: u32::from_be_bytes([c[4], c[5], c[6], c[7]]),
                src: u32::from_be_bytes([c[8], c[9], c[10], c[11]]),
            })
            .collect();
        for c in &cmds {
            let _ = decode(*c).to_string();
        }
        let mut r = Registers::new(&RegisterOptions { stereo_3d: script & 1 != 0, ..Default::default() });
        for pc in 0..=u32::from(script % 4) {
            let mut fx = Effects::default();
            let res = r.run(&cmds, i64::from(pc), RunOptions { max_steps: 5000, button: script & 2 != 0 }, Some(&mut fx));
            if res.kind == ResultKind::Error {
                assert!(res.err.is_some());
            }
        }
    });
}

fn ics_seed() -> Vec<u8> {
    // One display set: an ICS segment with no pages, then END.
    let mut seg = vec![0x18, 0, 13, 0x07, 0x80, 0x04, 0x38, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0x40, 0, 0, 0, 0, 0, 0, 0];
    seg[2] = (seg.len() - 3) as u8;
    seg.extend_from_slice(&[0x80, 0, 0]);
    seg
}

fn pcs_seed() -> Vec<u8> {
    let mut seg = vec![0x16, 0, 11, 0x07, 0x80, 0x04, 0x38, 0x10, 0, 0x80, 0, 0, 0];
    seg.extend_from_slice(&[0x80, 0, 0]);
    seg
}

/// The stream decoders, fed whatever a stream might carry: the result stays inside the limits.
#[test]
fn fuzz_graphics() {
    run_fuzz(&[ics_seed(), pcs_seed(), vec![0x81, 0, 4, 0x80, 0, 0, 0]], |b, _| {
        if let Ok(m) = load_menu(|f| {
            f(b, 0);
            Ok(())
        }) {
            assert!(m.width <= 4096 && m.height <= 4096);
        }
        if let Ok(w) = subtitles(
            |f| {
                f(b, 90000);
                Ok(())
            },
            0,
            0,
        ) {
            for s in &w.subtitles {
                assert!(s.image.rect.dx() <= 4096 && s.image.rect.dy() <= 4096);
            }
        }
        let _ = text_subtitles(
            |f| {
                f(b, 0);
                Ok(())
            },
            1,
        );
    });
}

/// Whatever arrives over the wire either fails or draws safely.
#[test]
fn fuzz_transfer() {
    let menu = super::super::transfer::test_menu();
    let sounds =
        Sounds::from_parts(vec![crate::sound::SoundClip { channels: 2, rate: 48000, offset: 2, length: 4 }], vec![0, 0, 1, 2, 3, 4, 0]);
    let seeds = vec![serde_json::to_vec(&menu).unwrap(), serde_json::to_vec(&sounds).unwrap(), b"{}".to_vec()];
    run_fuzz(&seeds, |b, _| {
        if let Ok(m) = serde_json::from_slice::<Menu>(b) {
            assert!(m.width <= 4096 && m.height <= 4096);
            let none = std::collections::HashMap::new();
            for p in &m.pages {
                let v = p.visible(&none, &none);
                let _ = m.render(p, &v, 1);
                for i in 0..p.r#in.effects.len() {
                    let _ = m.draw_effect(&p.r#in, i as i64);
                }
            }
        }
        if let Ok(s) = serde_json::from_slice::<Sounds>(b) {
            for i in 0..s.clips.len() {
                let _ = s.wav(i as i64);
            }
        }
    });
}
