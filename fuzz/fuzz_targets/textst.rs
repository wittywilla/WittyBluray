// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A text subtitle stream's segments; the first byte is the character coding.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray::textst::text_subtitles;
use witty_bluray_fuzz::segments;

fuzz_target!(|data: &[u8]| {
    let Some((&coding, rest)) = data.split_first() else {
        return;
    };
    let _ = text_subtitles(|f| segments(rest, f), i64::from(coding));
});
