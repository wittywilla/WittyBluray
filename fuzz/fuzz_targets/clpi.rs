// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Clip information: time bases, programs and entry-point maps. An even first byte has the file's mark put right.

#![no_main]

use libfuzzer_sys::fuzz_target;
use witty_bluray_fuzz::marked;

fuzz_target!(|data: &[u8]| {
    let b = marked(data, b"HDMV");
    let Ok(c) = witty_bluray::parse_clip("00001", &b) else { return };
    let _ = c.duration();
    let _ = c.playable_seconds(c.size());
    for stc in -1..3 {
        for pts in [0, 45000, 1 << 31, u32::MAX] {
            c.entry_at(c.video_pid(), stc, pts);
            c.entry_after(c.video_pid(), stc, pts);
        }
    }
    c.end_pts(0);
    c.stc_range(1);
});
