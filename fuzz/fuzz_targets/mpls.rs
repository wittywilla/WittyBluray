// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A playlist, and its chapters. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"MPLS");
    let Ok(p) = witty_bluray::parse_playlist(1, &b) else { return };
    let _ = p.chapters();
});
