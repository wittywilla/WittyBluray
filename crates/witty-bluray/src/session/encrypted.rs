// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The session's own refusal of encrypted discs: it reads the disc's streams itself before anything
//! else is done with the disc, so it holds whatever another reader would say. The engine never
//! decrypts anything.
//!
//! How AACS shows in a stream: see `crate::open::unit_encrypted`. A disc with an AACS folder and no
//! stream that could be read counts as encrypted, since nothing could be checked.

use witty_disc_fs::DiscFs;

use crate::open::{ALIGNED_UNIT, unit_encrypted};
use crate::ts::PACKET_SIZE;

/// How many of a disc's largest streams are looked at.
const MAX_SAMPLED: usize = 3;

/// Samples a stream at its start and in the middle, as a clear intro can front an encrypted film.
/// Gives whether it is scrambled, and whether anything could be read of it.
fn stream_scrambled(r: &dyn witty_isofs::Image, size: i64) -> (bool, bool) {
    let mut sampled = false;
    let unit = ALIGNED_UNIT as i64;
    for at in [0, size / 2 / unit * unit] {
        let mut buf = vec![0u8; ALIGNED_UNIT * 8];
        let n = r.read_at(&mut buf, at).unwrap_or(0);
        if n < ALIGNED_UNIT {
            continue;
        }
        sampled = true;
        let mut units = 0;
        let mut u = 0;
        while u + ALIGNED_UNIT <= n {
            if unit_encrypted(&buf[u..u + ALIGNED_UNIT]) {
                units += 1;
            }
            u += ALIGNED_UNIT;
        }
        let mut ts_scrambled = 0;
        let mut i = 0;
        while i + PACKET_SIZE <= n {
            if buf[i + 4] == 0x47 && buf[i + 7] & 0xc0 != 0 {
                ts_scrambled += 1;
            }
            i += PACKET_SIZE;
        }
        if units >= 2 || ts_scrambled > 16 {
            return (true, true);
        }
    }
    (false, sampled)
}

fn is_stream_name(up: &str) -> bool {
    up.ends_with(".M2TS") || up.ends_with(".MTS")
}

/// Says whether a Blu-ray's files are encrypted, from its streams: the largest few are sampled at
/// their start and in the middle. A disc with an AACS folder and no stream that could be read counts
/// as encrypted: nothing could be checked.
pub fn scrambled(fs: &dyn DiscFs) -> bool {
    let mut aacs = false;
    let mut streams: Vec<(i64, &str)> = Vec::new();
    for f in fs.files() {
        let up = f.path.replace('\\', "/").to_uppercase();
        let up = up.trim_start_matches('/');
        if up.starts_with("AACS/") {
            aacs = true;
        }
        if is_stream_name(up) && up.contains("STREAM/") {
            streams.push((f.size, &f.path));
        }
    }
    streams.sort_by_key(|b| std::cmp::Reverse(b.0));
    streams.truncate(MAX_SAMPLED);
    let mut sampled = false;
    for (size, path) in streams {
        let Ok(img) = fs.open(path) else { continue };
        let (bad, read) = stream_scrambled(img.as_ref(), size);
        sampled |= read;
        if bad {
            return true;
        }
    }
    !sampled && aacs
}
