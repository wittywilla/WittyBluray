// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A whole disc held in memory: opened (with its backups), ranked, checked, its streams demuxed
//! and played a few steps. The input picks a seed disc (first byte), says whether the damage goes
//! to the backups too (second), and patches its files (see `witty_bluray_fuzz::Memory::patch`).

#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use witty_bluray::nav::{Nav, NavOptions};
use witty_bluray::{Disc, RankOptions, open_source};
use witty_bluray_fuzz::Memory;

const BASES: &[&[u8]] = &[
    include_bytes!("../bases/synth"),
    include_bytes!("../bases/simple"),
    include_bytes!("../bases/subtitles"),
    include_bytes!("../bases/bdj"),
];

fuzz_target!(|data: &[u8]| {
    let [base, flags, patches @ ..] = data else {
        return;
    };
    let mut disc = Memory::parse(BASES[usize::from(*base) % BASES.len()]);
    disc.patch(patches, flags & 1 != 0);
    if let Ok(d) = open_source(Box::new(disc)) {
        look(d);
    }
});

fn look(d: Disc) {
    let r = d.analyze(&RankOptions::default());
    let _ = r.explain();
    d.consistency();
    d.bdj_static_hints();
    let _ = d.first_play_reach();
    let _ = d.title_reach(1);
    let _ = d.sounds();
    let _ = d.meta();
    let _ = d.episodes();
    for p in d.playlists.values().take(3) {
        let _ = p.chapters();
        let _ = d.playlist_duration(p);
        let Some(item) = p.items.iter().find(|i| !i.ig.is_empty()).or(p.items.first()) else { continue };
        let _ = d.clip_lead(&item.clip, 0x1011, 0, &[]);
        if let Some(s) = item.ig.first() {
            let _ = d.load_menu(&item.clip, s.pid, 4096);
        }
        if let Some(s) = item.pg.first() {
            let _ = d.subtitles(&item.clip, s.pid, 0, 0);
            let _ = d.text_subtitles(&item.clip, s.pid, i64::from(s.char_code));
        }
    }
    let mut nav = Nav::new(Arc::new(d), NavOptions::default());
    nav.start();
    for _ in 0..4 {
        nav.playlist_ended();
    }
    nav.menu_call();
    nav.resume();
    nav.play_title(1);
    nav.skip_item(1);
}
