// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! index.bdmv: the disc's titles. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"INDX");
    let _ = witty_bluray::parse_index(&b);
});
