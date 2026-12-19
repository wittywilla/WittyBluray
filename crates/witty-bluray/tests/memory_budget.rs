// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The memory the engine may use on the worst disc there is: about 2,000 playlists, more than any
//! retail disc carries. Low-end machines are a first concern, so the bytes are counted, not
//! guessed: this test binary's allocator is wrapped by `cap`, which keeps the peak and the total.
//! It is a binary of its own so that no other test's allocations are counted.

use cap::Cap;
use std::alloc::System;
use witty_bluray::heuristics::RankOptions;
use witty_bluray::open::open_source;
use witty_bluray::synth::big_disc;

#[global_allocator]
static ALLOC: Cap<System> = Cap::new(System, usize::MAX);

/// The most the engine may hold at once while opening and ranking the stress disc, in MiB, above
/// what the disc's own files take (an upper bound: the peak ever, less what was held before).
/// Measured 36.7 MiB (2026-12-17, macOS arm64, debug and release alike; the count is the same).
/// See `docs/RUST-PORT.md`, "Budgets".
const PEAK_MIB: usize = 56;
/// The most it may allocate in all while doing it, in MiB. Measured 68.5.
const TOTAL_MIB: usize = 104;

#[test]
fn stress_disc_memory_is_bounded() {
    let (disc, feature) = big_disc(2000);
    let src = disc.source();
    let before_total = ALLOC.total_allocated();
    let before_now = ALLOC.allocated();
    let d = open_source(Box::new(src)).expect("open");
    let r = d.analyze(&RankOptions::default());
    assert_eq!(r.main, Some(feature), "main {:?}, want {feature:05}", r.main);
    let total = ALLOC.total_allocated() - before_total;
    let peak = ALLOC.max_allocated().saturating_sub(before_now);
    eprintln!("stress disc: peak {} KiB above the disc's own files, {} KiB allocated in all", peak >> 10, total >> 10);
    assert!(peak >> 20 <= PEAK_MIB, "peak {} MiB, limit {PEAK_MIB} MiB", peak >> 20);
    assert!(total >> 20 <= TOTAL_MIB, "{} MiB allocated in all, limit {TOTAL_MIB} MiB", total >> 20);
}
