// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A Java class file's constant pool, read for the playlist numbers it names. An even first byte
//! has the class file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let _ = witty_bluray::class_constants(&marked(data, &[0xca, 0xfe, 0xba, 0xbe]));
});
