// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BDMV/CLIPINF/xxxxx.clpi describes one stream file (an .m2ts clip): its programs and their
//! streams, its time bases, and the entry-point map that turns a time into a byte position, which
//! is how a player starts a play item at its IN time or seeks to a chapter.

use crate::bytes::{OutOfBounds, Rd, ticks45};
use crate::{Error, Result};

/// One .clpi file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clip {
    /// Five digits.
    pub name: String,
    /// The format version.
    pub version: String,
    /// 1 = a normal transport stream.
    pub stream_type: i32,
    /// 1 = main movie, 2 = time-based slideshow, 3 = browsable slideshow pictures, 4 = browsable
    /// slideshow audio, 5 = IG menu, 6 = text subtitles, 7 = other sub-path streams (secondary
    /// audio or video).
    pub application_type: i32,
    /// Bytes per second of the transport stream.
    pub ts_rate: i32,
    /// Source packets (192 bytes each).
    pub packets: u32,
    /// The time bases.
    pub stc: Vec<STCSequence>,
    /// The programs.
    pub programs: Vec<Program>,
    /// The entry-point maps.
    pub ep_maps: Vec<EPMap>,
    /// The arrival-time sequences: stretches of the file recorded in one go. A clip mastered for
    /// a disc has one; a second one means the packet clock restarts mid-file.
    pub atc: Vec<ATCSequence>,
    /// The parts of the file that were damaged and done without (the program table, the
    /// entry-point map). The clip's length and time bases were still read.
    pub warnings: Vec<String>,
}

/// One arrival-time sequence and the time bases inside it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ATCSequence {
    /// Where it starts.
    pub start_spn: u32,
    /// The ID of its first time base.
    pub first_stc: i32,
    /// How many time bases it holds.
    pub stcs: i32,
}

/// A stretch of the clip with one continuous clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct STCSequence {
    /// The number play items name it by.
    pub id: i32,
    /// Index into `Clip::atc`.
    pub atc: usize,
    /// The PCR's PID.
    pub pcr_pid: u16,
    /// Where it starts.
    pub start_spn: u32,
    /// Presentation start, 45 kHz.
    pub start: u32,
    /// Presentation end, 45 kHz.
    pub end: u32,
}

/// One program of the transport stream and its streams.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// Where it starts.
    pub start_spn: u32,
    /// The PMT's PID.
    pub pmt_pid: u16,
    /// Its streams.
    pub streams: Vec<ClipStream>,
}

/// One elementary stream as the clip describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipStream {
    /// Its PID.
    pub pid: u16,
    /// Its MPEG-TS stream type.
    pub coding: u8,
    /// Video format or audio layout.
    pub format: i32,
    /// Frame rate or sample rate code.
    pub rate: i32,
    /// Video: 2 = 4:3, 3 = 16:9.
    pub aspect: i32,
    /// Language.
    pub lang: String,
    /// HEVC video: 0 = SDR, 1 = HDR10, 2 = Dolby Vision.
    pub dynamic_range: i32,
    /// HEVC video: 1 = BT.709, 2 = BT.2020.
    pub color_space: i32,
}

/// Maps presentation times to source packet numbers for one stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EPMap {
    /// The stream's PID.
    pub pid: u16,
    /// In time order.
    pub entries: Vec<EPEntry>,
}

/// One entry point: a packet at which decoding can start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EPEntry {
    /// Presentation time, 45 kHz.
    pub pts: u32,
    /// Source packet number; byte offset = spn * 192.
    pub spn: u32,
    /// The packet is a point where a seamless angle change may happen.
    pub angle_change: bool,
}

impl Clip {
    /// The clip's length in bytes.
    pub fn size(&self) -> i64 {
        i64::from(self.packets) * 192
    }

    /// Finds a stream by PID.
    pub fn stream(&self, pid: u16) -> Option<&ClipStream> {
        self.programs.iter().flat_map(|p| p.streams.iter()).find(|s| s.pid == pid)
    }

    /// The clip's main video stream, or 0.
    pub fn video_pid(&self) -> u16 {
        self.programs
            .iter()
            .flat_map(|p| p.streams.iter())
            .find(|s| matches!(s.coding, 0x01 | 0x02 | 0x1b | 0x24 | 0xea))
            .map_or(0, |s| s.pid)
    }

    /// The clip's length in seconds from its time bases.
    pub fn duration(&self) -> f64 {
        self.stc.iter().filter(|s| s.end > s.start).map(|s| ticks45(s.end - s.start)).sum()
    }

    /// Returns the entry point at or before the time (45 kHz) in the stream, so a player can
    /// start reading there. `None` when the clip has no entry-point map for that stream.
    pub fn spn_at(&self, pid: u16, pts: u32) -> Option<EPEntry> {
        self.entry_at(pid, -1, pts)
    }

    /// `spn_at` within one time base. A clip with several (the clock restarts mid-file, as when
    /// studios join separately encoded reels) has the same times more than once, and its entries
    /// are not in time order overall, so a play item's time only means something inside its own
    /// time base. `stc` -1 searches the whole map. A stream with no map of its own uses the
    /// clip's first one (audio-only clips map their audio).
    pub fn entry_at(&self, pid: u16, stc: i32, pts: u32) -> Option<EPEntry> {
        let entries = self.ep_entries(pid, stc);
        if entries.is_empty() {
            return None;
        }
        let k = entries.partition_point(|e| e.pts <= pts);
        Some(if k == 0 { entries[0] } else { entries[k - 1] })
    }

    /// A stream's entry points within one time base.
    fn ep_entries(&self, pid: u16, stc: i32) -> &[EPEntry] {
        let m = self
            .ep_maps
            .iter()
            .find(|m| m.pid == pid && !m.entries.is_empty())
            .or_else(|| self.ep_maps.iter().find(|m| !m.entries.is_empty()));
        let Some(m) = m else { return &[] };
        let mut entries = &m.entries[..];
        if let Some((from, to)) = self.stc_range(stc) {
            let lo = entries.partition_point(|e| e.spn < from);
            let hi = entries.partition_point(|e| e.spn < to);
            if lo < hi {
                entries = &entries[lo..hi];
            }
        }
        entries
    }

    /// The first entry point after a time on a video stream, within that time base; `None` when
    /// there is none.
    pub fn entry_after(&self, pid: u16, stc: i32, pts: u32) -> Option<EPEntry> {
        let entries = self.ep_entries(pid, stc);
        let k = entries.partition_point(|e| e.pts <= pts);
        entries.get(k).copied()
    }

    /// The source packets of a time base; `None` when the clip has only one, or no such number.
    pub fn stc_range(&self, stc: i32) -> Option<(u32, u32)> {
        if stc < 0 || self.stc.len() < 2 {
            return None;
        }
        let i = self.stc.iter().position(|s| s.id == stc)?;
        let to = self.stc.get(i + 1).map_or(self.packets, |n| n.start_spn);
        Some((self.stc[i].start_spn, to))
    }

    /// Where a time base ends (45 kHz), or 0 when the clip does not say.
    pub fn end_pts(&self, stc: i32) -> u32 {
        if let Some(s) = self.stc.iter().find(|s| s.id == stc) {
            return s.end;
        }
        self.stc.last().map_or(0, |s| s.end)
    }
}

/// Limits on what one clip information file may make the parser keep. A three-hour film has some
/// twenty thousand entry points.
pub(crate) const MAX_EP_ENTRIES_PER_CLIP: usize = 1 << 19;
/// A clip has one STC sequence for each break in its clock, a handful at most; 32 ATC sequences of up to 255 each would be 8,160.
pub(crate) const MAX_STC_PER_CLIP: usize = 1024;

/// Parses one .clpi file. The header, the clip information and the time bases must be readable;
/// a damaged program table or entry-point map is left out and named in `warnings`, because the
/// clip's length and time bases are enough to describe and rank what plays it.
pub fn parse_clip(name: &str, b: &[u8]) -> Result<Clip> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "HDMV" {
        return Err(Error::parse("not a clip information file"));
    }
    let mut c = Clip { name: name.to_string(), version: r.str(4, 4), ..Default::default() };
    let (seq_start, prog_start, cpi_start) = (i64::from(r.u32(8)), i64::from(r.u32(12)), i64::from(r.u32(16)));
    // ClipInfo
    c.stream_type = i32::from(r.u8(46));
    c.application_type = i32::from(r.u8(47));
    c.ts_rate = (r.u32(52) & 0x7fff_ffff) as i32;
    c.packets = r.u32(56);
    // SequenceInfo: ATC sequences, each with STC sequences.
    let mut o = seq_start + 5;
    let n_atc = i64::from(r.u8(o));
    o += 1;
    let mut i = 0;
    while i < n_atc && i < 32 && !r.failed() {
        let atc_start = r.u32(o);
        let n_stc = i32::from(r.u8(o + 4));
        let first = i32::from(r.u8(o + 5));
        o += 6;
        c.atc.push(ATCSequence { start_spn: atc_start, first_stc: first, stcs: n_stc });
        let mut j = 0;
        while j < n_stc && !r.failed() {
            if c.stc.len() < MAX_STC_PER_CLIP {
                c.stc.push(STCSequence {
                    id: first + j,
                    atc: i as usize,
                    pcr_pid: r.u16(o),
                    start_spn: r.u32(o + 2),
                    start: r.u32(o + 6),
                    end: r.u32(o + 10),
                });
            }
            o += 14;
            j += 1;
        }
        i += 1;
    }
    r.check().map_err(|e| Error::parse(e.to_string()))?;
    if let Err(e) = parse_clip_programs(&mut c, b, prog_start) {
        c.programs.clear();
        c.warnings.push(format!("program table: {e}"));
    }
    if cpi_start > 0
        && let Err(e) = parse_clip_cpi(&mut c, b, cpi_start)
    {
        c.warnings.push(format!("entry-point map: {e}"));
    }
    Ok(c)
}

fn parse_clip_programs(c: &mut Clip, b: &[u8], prog_start: i64) -> std::result::Result<(), OutOfBounds> {
    let mut r = Rd::new(b);
    let mut o = prog_start + 5;
    let n_prog = i64::from(r.u8(o));
    o += 1;
    let mut i = 0;
    while i < n_prog && i < 255 && !r.failed() {
        let mut p = Program { start_spn: r.u32(o), pmt_pid: r.u16(o + 4), streams: Vec::new() };
        let ns = i64::from(r.u8(o + 6));
        o += 8;
        let mut j = 0;
        while j < ns && j < 255 && !r.failed() {
            let mut s = ClipStream { pid: r.u16(o), ..Default::default() };
            let l = i64::from(r.u8(o + 2));
            s.coding = r.u8(o + 3);
            let a = o + 4;
            match s.coding {
                0x01 | 0x02 | 0x1b | 0x20 | 0x24 | 0xea => {
                    s.format = i32::from(r.u8(a) >> 4);
                    s.rate = i32::from(r.u8(a) & 15);
                    s.aspect = i32::from(r.u8(a + 1) >> 4);
                    if s.coding == 0x24 && l >= 5 {
                        s.dynamic_range = i32::from(r.u8(a + 2) >> 4);
                        s.color_space = i32::from(r.u8(a + 2) & 15);
                    }
                }
                0x03 | 0x04 | 0x80 | 0x81 | 0x82 | 0x83 | 0x84 | 0x85 | 0x86 | 0xa1 | 0xa2 => {
                    s.format = i32::from(r.u8(a) >> 4);
                    s.rate = i32::from(r.u8(a) & 15);
                    s.lang = r.str(a + 1, 3);
                }
                0x90 | 0x91 => s.lang = r.str(a, 3),
                0x92 => s.lang = r.str(a + 1, 3),
                _ => {}
            }
            if !r.failed() {
                p.streams.push(s);
            }
            o += 3 + l;
            j += 1;
        }
        if !r.failed() {
            c.programs.push(p);
        }
        i += 1;
    }
    r.check()
}

/// Reads the entry-point maps. A map that is damaged part of the way keeps the entries read so
/// far when they are in order, and is dropped otherwise; the maps before it stay.
fn parse_clip_cpi(c: &mut Clip, b: &[u8], cpi_start: i64) -> std::result::Result<(), OutOfBounds> {
    let mut r = Rd::new(b);
    if r.u32(cpi_start) == 0 || r.u16(cpi_start + 4) & 15 != 1 {
        return r.check(); // no map, or not an EP_map
    }
    let base = cpi_start + 6; // EP_map starts after the length and type
    let n = i64::from(r.u8(base + 1));
    let mut o = base + 2;
    let mut total = 0usize;
    let len = b.len() as i64;
    let mut i = 0;
    while i < n && i < 32 && !r.failed() {
        let mut m = EPMap { pid: r.u16(o), entries: Vec::new() };
        // 48 bits: 10 reserved, 4 stream type, 16 coarse entries, 18 fine entries.
        let v = u64::from(r.u16(o + 2)) << 32 | u64::from(r.u32(o + 4));
        let mut n_coarse = ((v >> 18) & 0xffff) as i64;
        let mut n_fine = (v & 0x3ffff) as i64;
        let start = base + i64::from(r.u32(o + 8));
        o += 12;
        i += 1;
        if r.failed() {
            break;
        }
        let mut e = Rd::new(b);
        let fine_start = start + i64::from(e.u32(start));
        let coarse = start + 4;
        // What the file is long enough to hold, whatever it claims.
        n_coarse = if (0..=len).contains(&coarse) { n_coarse.min((len - coarse) / 8) } else { 0 };
        n_fine = if (0..=len).contains(&fine_start) { n_fine.min((len - fine_start) / 4) } else { 0 };
        let room = (MAX_EP_ENTRIES_PER_CLIP - total) as i64;
        if n_fine > room {
            n_fine = room;
            c.warnings.push(format!("entry-point map: more than {MAX_EP_ENTRIES_PER_CLIP} entries; the rest were left out"));
        }
        m.entries = Vec::with_capacity(n_fine as usize);
        let mut next: i64 = 0; // the fine entry the next coarse entry must start at or after
        let mut k = 0;
        while k < n_coarse && !e.failed() {
            let w = e.u32(coarse + k * 8);
            let first = i64::from(w >> 14);
            let pts_coarse = u64::from(w & 0x3fff);
            let spn_coarse = e.u32(coarse + k * 8 + 4);
            let mut end = n_fine;
            if k + 1 < n_coarse {
                end = n_fine.min(i64::from(e.u32(coarse + (k + 1) * 8) >> 14));
            }
            k += 1;
            // Coarse entries name their fine entries in rising order. One that goes back would
            // read the same entries again (and a file of them could ask for billions), so it is
            // skipped.
            if first < next {
                continue;
            }
            let mut hi = spn_coarse & !0x1ffff;
            let mut prev = 0u32;
            let mut f = first;
            while f < end && !e.failed() {
                let w = e.u32(fine_start + f * 4);
                let low = w & 0x1ffff;
                if low < prev {
                    hi = hi.wrapping_add(0x20000); // packet numbers only rise: the low 17 bits wrapped inside this group
                }
                prev = low;
                // The 33-bit, 90 kHz time is split so that bit 19 is in both halves: the coarse
                // entry holds bits 32..19 as they were at its first fine entry, each fine entry
                // bits 19..9. The fine entry's bit 19 is the one that counts. Likewise the packet
                // number: the coarse entry has all 32 bits, the fine one the low 17.
                let pts90 = ((pts_coarse & !1) << 19) + (u64::from((w >> 17) & 0x7ff) << 9);
                m.entries.push(EPEntry { pts: (pts90 / 2) as u32, spn: hi.wrapping_add(low), angle_change: w >> 31 != 0 });
                f += 1;
            }
            next = next.max(end);
        }
        total += m.entries.len();
        if let Err(err) = e.check()
            && m.entries.is_empty()
        {
            c.warnings.push(format!("entry-point map for PID 0x{:04x}: {err}", m.pid));
            continue;
        }
        c.ep_maps.push(m);
    }
    r.check()
}
