// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! MovieObject.bdmv: the disc's navigation programs, and what they can reach. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"MOBJ");
    let Ok(objects) = witty_bluray::parse_movie_objects(&b) else { return };
    for (i, o) in objects.iter().enumerate().take(4) {
        let _ = witty_bluray::object_targets(o, i);
    }
});
