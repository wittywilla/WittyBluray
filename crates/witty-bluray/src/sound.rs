// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BDMV/AUXDATA/sound.bdmv: the short clips a menu plays when a button is selected or pressed.
//! They are uncompressed 48 kHz, 16-bit, big-endian PCM.

use crate::bytes::Rd;
use crate::{Error, Result};

/// A disc's sound.bdmv.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sounds {
    /// The clips, by the id buttons name.
    pub clips: Vec<SoundClip>,
    pub(crate) data: Vec<u8>,
}

/// One sound, by its place in the file (the id buttons name).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SoundClip {
    /// 1 or 2.
    pub channels: i64,
    /// Samples per second.
    pub rate: i64,
    pub(crate) offset: i64,
    pub(crate) length: i64,
}

/// The button sound id meaning "none".
pub const NO_SOUND: i64 = 0xff;

/// Parses sound.bdmv.
pub fn parse_sounds(b: &[u8]) -> Result<Sounds> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "BCLK" {
        return Err(Error::parse("not a sound file"));
    }
    let start = i64::from(r.u32(8));
    let n = i64::from(r.u8(45));
    let mut s = Sounds { clips: Vec::new(), data: b.to_vec() };
    let (mut i, mut p) = (0, 46i64);
    while i < n && !r.failed() {
        let ch = if r.u8(p) >> 4 == 3 { 2 } else { 1 };
        let mut c = SoundClip { channels: ch, rate: 48000, offset: start + i64::from(r.u32(p + 2)), length: i64::from(r.u32(p + 6)) };
        if c.offset < 0 || c.length < 0 || c.offset + c.length > b.len() as i64 {
            c.length = 0; // a damaged entry is a silent clip; the others still work
        }
        s.clips.push(c);
        i += 1;
        p += 10;
    }
    r.check().map_err(|e| Error::file("sound.bdmv", e.to_string()))?;
    Ok(s)
}

impl Sounds {
    /// Builds sounds from clips and the data they lie in (what travels between processes).
    pub(crate) fn from_parts(clips: Vec<SoundClip>, data: Vec<u8>) -> Self {
        Self { clips, data }
    }

    /// One clip as a WAV file, which every browser plays.
    pub fn wav(&self, id: i64) -> Option<Vec<u8>> {
        let c = usize::try_from(id).ok().and_then(|i| self.clips.get(i)).filter(|c| c.length != 0)?;
        let end = c.offset.checked_add(c.length & !1)?;
        let pcm = self.data.get(usize::try_from(c.offset).ok()?..usize::try_from(end).ok()?)?;
        let mut out = vec![0u8; 44 + pcm.len()];
        out[..4].copy_from_slice(b"RIFF");
        out[4..8].copy_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
        out[8..16].copy_from_slice(b"WAVEfmt ");
        out[16..20].copy_from_slice(&16u32.to_le_bytes());
        out[20..22].copy_from_slice(&1u16.to_le_bytes());
        out[22..24].copy_from_slice(&(c.channels as u16).to_le_bytes());
        out[24..28].copy_from_slice(&(c.rate as u32).to_le_bytes());
        out[28..32].copy_from_slice(&((c.rate * c.channels * 2) as u32).to_le_bytes());
        out[32..34].copy_from_slice(&((c.channels * 2) as u16).to_le_bytes());
        out[34..36].copy_from_slice(&16u16.to_le_bytes());
        out[36..40].copy_from_slice(b"data");
        out[40..44].copy_from_slice(&(pcm.len() as u32).to_le_bytes());
        for (i, pair) in pcm.chunks_exact(2).enumerate() {
            out[44 + i * 2] = pair[1];
            out[44 + i * 2 + 1] = pair[0];
        }
        Some(out)
    }
}
