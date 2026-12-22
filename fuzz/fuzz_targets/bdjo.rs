// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A BD-J object file. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"BDJO");
    let Ok(o) = witty_bluray::parse_bdj_object("00000", &b) else { return };
    let _ = o.autostart();
});
