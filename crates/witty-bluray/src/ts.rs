// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reading one elementary stream out of a clip. Blu-ray clips are MPEG transport streams in
//! 192-byte source packets (a 4-byte arrival stamp, then a 188-byte TS packet). Menu graphics
//! (IG) and subtitles (PG) travel in PES packets of private stream 1; this demuxer hands each PES
//! packet of one PID, with its presentation time, to a callback. It reads sequentially in large
//! chunks and never holds more than one PES packet, so it is light even on a 20 GB clip.

use crate::open::Disc;
use crate::{Error, Result};
use std::collections::HashSet;
use std::sync::Arc;
use witty_isofs::Image;

/// The size of a source packet.
pub const PACKET_SIZE: usize = 192;

/// Bounds one PES packet; graphics segments are far smaller.
const MAX_PES: usize = 4 << 20;

/// Reads a clip's bytes at logical offsets, across however many extents the file lies in.
#[derive(Clone)]
pub struct ClipReader {
    img: Arc<dyn Image>,
}

impl ClipReader {
    /// A reader over a clip's stream file.
    pub fn new(img: Arc<dyn Image>) -> Self {
        Self { img }
    }

    /// Reads clip bytes at a logical offset. Gives the bytes read, and the error when the
    /// operating system refused (a clip that is simply shorter gives fewer bytes and no error).
    pub fn read_at(&mut self, buf: &mut [u8], off: i64) -> (usize, Option<std::io::Error>) {
        match self.img.read_at(buf, off) {
            Ok(n) => (n, None),
            Err(e) => (0, Some(e)),
        }
    }
}

/// How much of a stretch is searched for its earliest packet: about half a second at the highest
/// rate a disc plays at, enough for every stream to show up, and little enough to do at the start
/// of a playlist.
const LEAD_PACKETS: usize = 16384; // 3 MB

impl Disc {
    /// Says how long before the first picture a stretch of a clip's earliest packet lies, in
    /// seconds: usually sound, stored ahead of its picture. A demuxer puts an input on its
    /// timeline by that packet, so whoever joins clips must allow for it. `video` is the
    /// picture's PID; 0 when nothing can be told. `only`, when not empty, limits which streams
    /// count.
    pub fn clip_lead(&self, clip: &str, video: u16, from: u32, only: &[u16]) -> f64 {
        let Ok(img) = self.clip_image(clip) else { return 0.0 };
        let mut rd = ClipReader::new(img);
        let mut buf = vec![0u8; LEAD_PACKETS * PACKET_SIZE];
        let (got, err) = rd.read_at(&mut buf, i64::from(from) * PACKET_SIZE as i64);
        if got < PACKET_SIZE || err.is_some() {
            return 0.0;
        }
        scan_lead(&buf[..got], video, only)
    }

    /// Reads the PES packets of one PID from a clip, from source packet `from` up to (not
    /// including) `to` (0 = the end). `f` receives each payload and its 90 kHz presentation time
    /// and returns false to stop reading.
    pub fn read_pid(&self, clip: &str, pid: u16, from: u32, to: u32, f: &mut dyn FnMut(&[u8], u64) -> bool) -> Result<()> {
        let img = self.clip_image(clip)?;
        let Some(c) = self.clip(clip) else {
            return Err(Error::other(format!("clip {clip}: no clip information")));
        };
        let to = if to == 0 || to > c.packets { c.packets } else { to };
        let mut rd = ClipReader::new(img);
        const CHUNK_PACKETS: u32 = 16384; // 3 MB
        let mut buf = vec![0u8; CHUNK_PACKETS as usize * PACKET_SIZE];
        let mut pes: Vec<u8> = Vec::new();
        let mut pts: u64 = 0;
        let mut pes_len: usize = 0;
        let flush = |pes: &mut Vec<u8>, pts: u64, f: &mut dyn FnMut(&[u8], u64) -> bool| -> bool {
            if pes.len() < 9 {
                pes.clear();
                return true;
            }
            let mut hdr = 9 + usize::from(pes[8]);
            if pes[3] == 0xbf {
                hdr = 6; // private stream 2 (text subtitles) has no header extension
            }
            if hdr > pes.len() {
                pes.clear();
                return true;
            }
            let keep = f(&pes[hdr..], pts);
            pes.clear();
            keep
        };
        let mut spn = from;
        while spn < to {
            let n = (to - spn).min(CHUNK_PACKETS);
            let want = n as usize * PACKET_SIZE;
            let (got, err) = rd.read_at(&mut buf[..want], i64::from(spn) * PACKET_SIZE as i64);
            if got < PACKET_SIZE {
                if let Some(e) = err {
                    return Err(e.into());
                }
                break;
            }
            let mut i = 0;
            while i + PACKET_SIZE <= got {
                let p = &buf[i + 4..i + PACKET_SIZE];
                i += PACKET_SIZE;
                if p[0] != 0x47 {
                    continue;
                }
                if u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]) != pid {
                    continue;
                }
                let pusi = p[1] & 0x40 != 0;
                let afc = (p[3] >> 4) & 3;
                let mut off = 4;
                if afc & 2 != 0 {
                    // adaptation field
                    off += 1 + usize::from(p[4]);
                }
                if afc & 1 == 0 || off >= p.len() {
                    continue;
                }
                let payload = &p[off..];
                if pusi {
                    if !pes.is_empty() && !flush(&mut pes, pts, f) {
                        return Ok(());
                    }
                    if payload.len() < 9 || payload[0] != 0 || payload[1] != 0 || payload[2] != 1 {
                        continue;
                    }
                    pes_len = usize::from(payload[4]) << 8 | usize::from(payload[5]);
                    pts = 0;
                    if payload[3] != 0xbf && payload[7] & 0x80 != 0 && payload.len() >= 14 {
                        pts = pts_of(&payload[9..14]);
                    }
                    pes.clear();
                    pes.extend_from_slice(payload);
                } else if !pes.is_empty() {
                    pes.extend_from_slice(payload);
                }
                if pes.len() > MAX_PES {
                    pes.clear();
                }
                // A PES with a known length is complete as soon as it is all here.
                if pes_len > 0 && pes.len() >= 6 + pes_len {
                    pes.truncate(6 + pes_len);
                    if !flush(&mut pes, pts, f) {
                        return Ok(());
                    }
                }
            }
            spn += u32::try_from(got / PACKET_SIZE).unwrap_or(u32::MAX);
            if err.is_some() || got < want {
                break;
            }
        }
        if !pes.is_empty() {
            flush(&mut pes, pts, f);
        }
        Ok(())
    }
}

/// The 33-bit presentation time out of the five bytes of a PES header's time field.
fn pts_of(q: &[u8]) -> u64 {
    u64::from((q[0] >> 1) & 7) << 30 | u64::from(q[1]) << 22 | u64::from(q[2] >> 1) << 15 | u64::from(q[3]) << 7 | u64::from(q[4] >> 1)
}

/// `Disc::clip_lead` on the bytes themselves.
pub(crate) fn scan_lead(b: &[u8], video: u16, only: &[u16]) -> f64 {
    let mut seen: HashSet<u16> = HashSet::new();
    let (mut first, mut earliest, mut other): (i64, i64, i64) = (-1, -1, -1);
    let mut i = 0;
    while i + PACKET_SIZE <= b.len() {
        let p = &b[i + 4..i + PACKET_SIZE];
        i += PACKET_SIZE;
        if p[0] != 0x47 || p[1] & 0x40 == 0 {
            continue;
        }
        let pid = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        if seen.contains(&pid) || (!only.is_empty() && !only.contains(&pid)) {
            continue;
        }
        let mut off = 4;
        if (p[3] >> 4) & 2 != 0 {
            off += 1 + usize::from(p[4]);
        }
        if off + 14 > p.len() || p[off] != 0 || p[off + 1] != 0 || p[off + 2] != 1 || p[off + 3] == 0xbf || p[off + 7] & 0x80 == 0 {
            continue;
        }
        let pts = pts_of(&p[off + 9..off + 14]) as i64;
        seen.insert(pid);
        if pid == video {
            first = pts;
        } else if (0x1200..0x1a00).contains(&pid) {
            // subtitles and menus
            if other < 0 || pts < other {
                other = pts;
            }
            continue;
        }
        if earliest < 0 || pts < earliest {
            earliest = pts;
        }
    }
    // Subtitles and menus only count when they lie just ahead of the rest.
    if other >= 0 && (earliest < 0 || (other < earliest && earliest - other < 90000)) {
        earliest = other;
    }
    if first < 0 || earliest < 0 || earliest >= first {
        return 0.0;
    }
    (first - earliest) as f64 / 90000.0
}
