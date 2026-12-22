// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A picture subtitle (PG) stream's segments.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray::pg::subtitles;
use witty_bluray_fuzz::segments;

fuzz_target!(|data: &[u8]| {
    let Ok(window) = subtitles(|f| segments(data, f), 0, 0) else { return };
    for s in window.subtitles.iter().take(2) {
        let _ = s.image.to_png();
    }
});
