// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A menu (IG) stream's segments, and the menu drawn.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray::ig::load_menu;
use witty_bluray_fuzz::segments;

fuzz_target!(|data: &[u8]| {
    let Ok(menu) = load_menu(|f| segments(data, f)) else { return };
    for page in menu.pages.iter().take(2) {
        let buttons: Vec<_> = page.bogs.iter().filter_map(|g| g.buttons.first()).take(4).collect();
        let selected = buttons.first().map_or(0, |b| b.id);
        let _ = menu.render(page, &buttons, selected);
    }
});
