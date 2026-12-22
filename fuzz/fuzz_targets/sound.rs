// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! AUXDATA/sound.bdmv: the menu's button sounds. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"BCLK");
    let Ok(s) = witty_bluray::sound::parse_sounds(&b) else { return };
    for id in [0, 1, 254] {
        let _ = s.wav(id);
    }
});
