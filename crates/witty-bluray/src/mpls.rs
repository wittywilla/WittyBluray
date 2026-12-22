// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BDMV/PLAYLIST/xxxxx.mpls: a playlist is what a title or a menu plays: a sequence of play
//! items, each a stretch of one clip (an .m2ts stream file) with the streams the user may choose
//! from; sub-paths for streams kept in other clips (menu graphics, secondary audio, 3D dependent
//! views); and marks, which are the chapters.

use crate::bytes::{Rd, ticks45};
use crate::{Error, Result};
use std::collections::HashMap;
use std::sync::Arc;

/// One .mpls file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playlist {
    /// The number in the file's name.
    pub number: i32,
    /// The format version.
    pub version: String,
    /// 1 = sequential, 2 = random, 3 = shuffle.
    pub playback_type: i32,
    /// How many items a random or shuffle playlist plays.
    pub playback_count: i32,
    /// User operations the disc forbids (see the `UO_` constants).
    pub uo_mask: u64,
    /// The user may jump around (chapter search, time search) when true.
    pub random_access: bool,
    /// The disc mixes button sounds and secondary audio into the primary audio.
    pub audio_mix: bool,
    /// It allows lossless output unmixed.
    pub lossless_bypass: bool,
    /// On a 3D playlist the base (2D) view is the right eye.
    pub right_eye_base: bool,
    /// The play items.
    pub items: Vec<PlayItem>,
    /// The sub-paths.
    pub sub_paths: Vec<SubPath>,
    /// The marks (chapters and link points).
    pub marks: Vec<Mark>,
    /// Sub-paths kept in the file's extension data, where 3D discs put the dependent view and
    /// Ultra HD discs the Dolby Vision layer. Stream entries never index them, so they are apart
    /// from `sub_paths`.
    pub ext_sub_paths: Vec<SubPath>,
    /// The playlist has a 3D stream table or a dependent-view sub-path (in `sub_paths` or in the
    /// extension data).
    pub stereo3d: bool,
    /// The blocks of extension data the file carries.
    pub extensions: Vec<Extension>,
    /// Where second pictures lie over the first, from the extension data.
    pub pip: Vec<Pip>,
    /// What was damaged in the file and done without: a stream table cut short, chapter marks
    /// that could not be read. The play items themselves were read, or parsing would have failed.
    pub warnings: Vec<String>,
}

/// One block of a playlist's extension data. ID1 2 with ID2 1 is the 3D stream table, ID1 2 with
/// ID2 2 more sub-paths, ID1 1 with ID2 1 picture-in-picture placement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Extension {
    /// First identifier.
    pub id1: i32,
    /// Second identifier.
    pub id2: i32,
    /// Its length in bytes.
    pub length: i64,
}

/// Where one second picture lies during one play item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pip {
    /// Index into `Playlist::items`.
    pub item: usize,
    /// Index into the item's `sec_video`.
    pub video: usize,
    /// What its times count in: 1 = the main path, the picture synchronous with it; 2 = the sub-path; 3 = the main
    /// path, the picture on its own clock.
    pub timeline: i32,
    /// Pixels no brighter than this are see-through, when the disc says so.
    pub luma_key: Option<u8>,
    /// Its places, in time order.
    pub places: Vec<PipPlace>,
}

/// A place of a second picture, from a time on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipPlace {
    /// 45 kHz ticks into the clip.
    pub time: u32,
    /// Left edge, in pixels of the main picture.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// 1 = its own size, 2 = half, 3 = a quarter, 4 = one and a half, 5 = the main picture's size.
    pub scale: i32,
}

/// A shared, read-only list of streams. Play items with the same stream table share one.
pub type Streams = Arc<[Stream]>;

/// One stretch of a clip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayItem {
    /// The clip's five-digit name, e.g. `00005`.
    pub clip: String,
    /// `M2TS`.
    pub codec: String,
    /// How this item joins the previous one: 1 = seamless (same clip continues), 5 = seamless
    /// across clips, 6 = a break (the player may pause briefly).
    pub connection_condition: i32,
    /// The clip's time base.
    pub stc_id: i32,
    /// Start, 45 kHz ticks into the clip.
    pub in_: u32,
    /// End, 45 kHz ticks into the clip.
    pub out: u32,
    /// User operations forbidden during the item.
    pub uo_mask: u64,
    /// Random access allowed.
    pub random_access: bool,
    /// 0 = none, 1 = a still of `still_time` seconds after the item, 2 = a still until the user acts.
    pub still_mode: i32,
    /// The still's length in seconds.
    pub still_time: i32,
    /// The clips of a multi-angle item; the first is the main angle (the same as `clip`).
    pub angles: Vec<AngleClip>,
    /// Angle changes are seamless.
    pub seamless_angles: bool,
    /// The angles have different audio.
    pub different_audios: bool,
    /// Video streams.
    pub video: Streams,
    /// Audio streams.
    pub audio: Streams,
    /// Subtitle streams.
    pub pg: Streams,
    /// Menu streams.
    pub ig: Streams,
    /// Secondary audio.
    pub sec_audio: Streams,
    /// Secondary video.
    pub sec_video: Streams,
    /// Picture-in-picture subtitles.
    pub pip_pg: Streams,
    /// Dolby Vision enhancement layers.
    pub dv: Streams,
}

impl PlayItem {
    /// The item's length in seconds.
    pub fn duration(&self) -> f64 {
        if self.out <= self.in_ {
            return 0.0;
        }
        ticks45(self.out - self.in_)
    }

    /// Subtitle stream `n`, from 0: those of picture in picture are numbered on after the film's own.
    pub fn subtitle(&self, n: usize) -> Option<&Stream> {
        self.pg.get(n).or_else(|| self.pip_pg.get(n.checked_sub(self.pg.len())?))
    }
}

/// One angle's clip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AngleClip {
    /// The clip's name.
    pub clip: String,
    /// `M2TS`.
    pub codec: String,
    /// Its time base.
    pub stc_id: i32,
}

/// One selectable stream of a play item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stream {
    /// video, audio, pg (subtitles), ig (menu), sec-audio, sec-video, pip-pg, dv.
    pub kind: &'static str,
    /// Where the stream is: 1 = in this item's clip, 2 = in a sub-path's clip, 3 = in a sub-path
    /// (text subtitles), 4 = in a sub-path clip with its own PID.
    pub entry_type: i32,
    /// The stream's PID.
    pub pid: u16,
    /// The sub-path it lies in.
    pub sub_path: usize,
    /// The numbered clip of that sub-path's item.
    pub sub_clip: usize,
    /// MPEG-TS stream type: 0x1b H.264, 0x24 HEVC, 0xea VC-1, 0x02 MPEG-2, 0x20 MVC; 0x80 LPCM,
    /// 0x81 AC-3, 0x82 DTS, 0x83 TrueHD, 0x84 E-AC-3, 0x85 DTS-HD, 0x86 DTS-HD MA; 0x90 PG, 0x91
    /// IG, 0x92 text.
    pub coding: u8,
    /// Video: 1 480i 2 576i 3 480p 4 1080i 5 720p 6 1080p 7 576p 8 2160p; audio: 1 mono 3 stereo
    /// 6 multi-channel 12 stereo+multi.
    pub format: i32,
    /// Video frame rate (see `Index::frame_rate`); audio: 1 48 kHz, 4 96 kHz, 5 192 kHz, 12 48/192, 14 48/96.
    pub rate: i32,
    /// Language, three letters.
    pub lang: String,
    /// Text subtitles: character coding.
    pub char_code: i32,
    /// UHD (HEVC) video: 0 = SDR, 1 = HDR10, 2 = Dolby Vision.
    pub dynamic_range: i32,
    /// UHD: 1 = BT.709, 2 = BT.2020.
    pub color_space: i32,
    /// The stream carries HDR10+ metadata.
    pub hdr10_plus: bool,
    /// Secondary audio: the main audio streams it may be mixed into; secondary video: the secondary audio streams
    /// that go with it. Both count from 0.
    pub with_audio: Vec<u8>,
    /// Secondary video: the picture-in-picture subtitles that go with it, from 0.
    pub with_pg: Vec<u8>,
}

impl Stream {
    /// A readable name for the stream's coding.
    pub fn coding_name(&self) -> String {
        match self.coding {
            0x01 => "MPEG-1 video",
            0x02 => "MPEG-2 video",
            0x1b => "H.264",
            0x20 => "H.264 MVC (3D)",
            0x24 => "HEVC",
            0xea => "VC-1",
            0x03 | 0x04 => "MPEG audio",
            0x80 => "LPCM",
            0x81 => "AC-3",
            0x82 => "DTS",
            0x83 => "TrueHD",
            0x84 => "E-AC-3",
            0x85 => "DTS-HD",
            0x86 => "DTS-HD Master Audio",
            0xa1 => "E-AC-3 (secondary)",
            0xa2 => "DTS-HD (secondary)",
            0x90 => "subtitles (PG)",
            0x91 => "menu graphics (IG)",
            0x92 => "text subtitles",
            c => return format!("type 0x{c:02x}"),
        }
        .to_string()
    }
}

/// A sequence of sub play items with streams that play alongside the main path: out-of-mux menu
/// graphics, secondary audio or video, picture-in-picture, text subtitles, or a 3D dependent view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubPath {
    /// 2 = primary audio of a browsable slideshow, 3 = IG menu, 4 = text subtitles, 5 =
    /// out-of-mux synchronous (secondary audio/video), 6 = out-of-mux asynchronous PiP, 7 =
    /// in-mux synchronous PiP, 8 = 3D dependent view (MVC), 9 = 3D dependent view with PiP.
    pub type_: i32,
    /// It repeats.
    pub repeat: bool,
    /// Its items.
    pub items: Vec<SubPlayItem>,
}

/// One stretch of a clip in a sub-path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubPlayItem {
    /// The clip's name.
    pub clip: String,
    /// `M2TS`.
    pub codec: String,
    /// How it joins the previous item.
    pub connection_condition: i32,
    /// Its time base.
    pub stc_id: i32,
    /// Start (45 kHz).
    pub in_: u32,
    /// End (45 kHz).
    pub out: u32,
    /// The main path's play item this one is synchronised with.
    pub sync_item: usize,
    /// And the time in it (45 kHz).
    pub sync_start: u32,
    /// The other clips of a multi-clip item.
    pub multi_clips: Vec<AngleClip>,
}

/// A chapter (type 1, "entry mark") or a link point (type 2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mark {
    /// 1 = entry mark, 2 = link point.
    pub type_: i32,
    /// Index into `Playlist::items`.
    pub item: usize,
    /// 45 kHz ticks into the clip, in the item's time base.
    pub time: u32,
    /// The stream it applies to, 0xffff for all.
    pub pid: u16,
    /// Its duration.
    pub duration: u32,
}

/// Menu key forbidden.
pub const UO_MENU_CALL: u64 = 1 << 63;
/// Title search forbidden.
pub const UO_TITLE_SEARCH: u64 = 1 << 62;
/// Chapter search forbidden.
pub const UO_CHAPTER_SEARCH: u64 = 1 << 61;
/// Time search forbidden.
pub const UO_TIME_SEARCH: u64 = 1 << 60;
/// Skip to next forbidden.
pub const UO_SKIP_TO_NEXT: u64 = 1 << 59;
/// Skip back forbidden.
pub const UO_SKIP_BACK: u64 = 1 << 58;
/// Play forbidden.
pub const UO_PLAY: u64 = 1 << 57;
/// Stop forbidden.
pub const UO_STOP: u64 = 1 << 56;
/// Pause on forbidden.
pub const UO_PAUSE_ON: u64 = 1 << 55;
/// Pause off forbidden.
pub const UO_PAUSE_OFF: u64 = 1 << 54;
/// Still off forbidden.
pub const UO_STILL_OFF: u64 = 1 << 53;
/// Forward forbidden.
pub const UO_FORWARD: u64 = 1 << 52;
/// Backward forbidden.
pub const UO_BACKWARD: u64 = 1 << 51;
/// Resume forbidden.
pub const UO_RESUME: u64 = 1 << 50;
/// Move up forbidden.
pub const UO_MOVE_UP: u64 = 1 << 49;
/// Move down forbidden.
pub const UO_MOVE_DOWN: u64 = 1 << 48;
/// Move left forbidden.
pub const UO_MOVE_LEFT: u64 = 1 << 47;
/// Move right forbidden.
pub const UO_MOVE_RIGHT: u64 = 1 << 46;
/// Select forbidden.
pub const UO_SELECT: u64 = 1 << 45;
/// Activate forbidden.
pub const UO_ACTIVATE: u64 = 1 << 44;
/// Select and activate forbidden.
pub const UO_SELECT_ACTIVE: u64 = 1 << 43;
/// Primary audio change forbidden.
pub const UO_PRIMARY_AUDIO: u64 = 1 << 42;
/// Angle change forbidden.
pub const UO_ANGLE: u64 = 1 << 40;
/// Pop-up on forbidden.
pub const UO_POPUP_ON: u64 = 1 << 39;
/// Pop-up off forbidden.
pub const UO_POPUP_OFF: u64 = 1 << 38;
/// Subtitles on/off forbidden.
pub const UO_PG_ENABLE: u64 = 1 << 37;
/// Subtitle change forbidden.
pub const UO_PG_CHANGE: u64 = 1 << 36;
/// Secondary video on/off forbidden.
pub const UO_SEC_VIDEO_ON: u64 = 1 << 35;
/// Secondary video change forbidden.
pub const UO_SEC_VIDEO: u64 = 1 << 34;
/// Secondary audio on/off forbidden.
pub const UO_SEC_AUDIO_ON: u64 = 1 << 33;
/// Secondary audio change forbidden.
pub const UO_SEC_AUDIO: u64 = 1 << 32;
/// Picture-in-picture subtitle change forbidden.
pub const UO_PIP_PG: u64 = 1 << 30;

impl Playlist {
    /// Finds the clip a stream outside the main path is in: its sub-path and the numbered clip
    /// of that sub-path's first item.
    pub fn sub_clip(&self, s: &Stream) -> &str {
        let Some(sp) = self.sub_paths.get(s.sub_path) else { return "" };
        let Some(it) = sp.items.first() else { return "" };
        if s.sub_clip >= 1 && s.sub_clip <= it.multi_clips.len() {
            return &it.multi_clips[s.sub_clip - 1].clip;
        }
        &it.clip
    }

    /// Where a second picture lies when the play item's clip is at `main` and its own at `own` (45 kHz): the disc's
    /// times count in one or the other. Its first place before any of them.
    pub fn pip_place(&self, item: usize, video: usize, main: u32, own: u32) -> Option<PipPlace> {
        let p = self.pip.iter().find(|p| p.item == item && p.video == video)?;
        let time = if p.timeline == 2 { own } else { main };
        p.places.iter().rfind(|x| x.time <= time).or(p.places.first()).copied()
    }
}

/// What one playlist file may make the parser keep. The format allows 999 play items; a file is
/// given some slack, not the 16 MB it may be long.
pub(crate) const MAX_PLAY_ITEMS: usize = 1000;
/// The count of marks is 16 bits; real playlists carry at most a few hundred chapters and marks.
pub(crate) const MAX_MARKS: usize = 10000;
/// The format's own limits add up to 640.
pub(crate) const MAX_STREAMS_PER_ITEM: usize = 700;
/// Over all play items of one playlist: the 999 items times 700 would be 700,000 stream entries from one file.
pub(crate) const MAX_PLAYLIST_STREAMS: usize = 1 << 16;
/// Places of second pictures over all of a playlist's tables, which may name the same bytes again and again.
pub(crate) const MAX_PIP_PLACES: usize = 1 << 14;

/// Shares the parsed stream tables of play items whose tables are byte for byte the same, within
/// a playlist and across a disc. An obfuscated disc repeats one table tens of thousands of
/// times; parsed once, a thousand decoy playlists cost little more than their play items. Shared
/// tables are read-only.
#[derive(Debug, Default)]
pub(crate) struct StnCache {
    m: HashMap<Vec<u8>, Arc<StnTable>>,
    /// Parsed streams held, for the disc's budget.
    pub(crate) streams: usize,
}

#[derive(Debug, Default)]
struct StnTable {
    video: Streams,
    audio: Streams,
    pg: Streams,
    ig: Streams,
    sec_audio: Streams,
    sec_video: Streams,
    pip_pg: Streams,
    dv: Streams,
    count: usize,
    /// Cut short by the playlist's budget, so not for sharing.
    full: bool,
    warn: String,
}

/// Parses one .mpls file. The play items must be readable. A stream table that runs past its own
/// length keeps the streams read so far, and unreadable chapter marks, sub-paths or extension
/// data are left out; each is named in `warnings`.
pub fn parse_playlist(number: i32, b: &[u8]) -> Result<Playlist> {
    parse_playlist_cached(number, b, &mut StnCache::default())
}

pub(crate) fn parse_playlist_cached(number: i32, b: &[u8], cache: &mut StnCache) -> Result<Playlist> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "MPLS" {
        return Err(Error::parse("not a playlist file"));
    }
    let mut pl = Playlist { number, version: r.str(4, 4), ..Default::default() };
    let (pl_start, mark_start, ext_start) = (i64::from(r.u32(8)), i64::from(r.u32(12)), i64::from(r.u32(16)));
    // AppInfoPlayList
    pl.playback_type = i32::from(r.u8(45));
    pl.playback_count = i32::from(r.u16(46));
    pl.uo_mask = r.u64(48);
    let af = r.u16(56);
    pl.random_access = af & 0x8000 == 0;
    pl.audio_mix = af & 0x4000 != 0;
    pl.lossless_bypass = af & 0x2000 != 0;
    pl.right_eye_base = af & 0x1000 != 0;
    // PlayList
    let mut o = pl_start;
    let n_items = usize::from(r.u16(o + 6));
    let n_sub = usize::from(r.u16(o + 8));
    o += 10;
    if n_items > MAX_PLAY_ITEMS || n_sub > 255 {
        return Err(Error::parse(format!("{n_items} play items and {n_sub} sub-paths is more than a playlist can have")));
    }
    let mut streams = 0usize;
    let mut i = 0;
    while i < n_items && !r.failed() {
        let l = i64::from(r.u16(o));
        if !r.fits(o + 2, 32) {
            // the fixed part of a play item
            break;
        }
        // The item is read inside its own length when that is believable, so a damaged stream
        // table cannot read into the next item.
        let mut ir = r.rest(o + 2);
        if l >= 32 && r.fits(o + 2, l) {
            ir = r.at(o + 2, l);
        }
        let (it, warn) = parse_play_item(&ir, cache, MAX_PLAYLIST_STREAMS.saturating_sub(streams));
        streams += it.video.len()
            + it.audio.len()
            + it.pg.len()
            + it.ig.len()
            + it.sec_audio.len()
            + it.sec_video.len()
            + it.pip_pg.len()
            + it.dv.len();
        if !warn.is_empty() && pl.warnings.len() < 8 {
            pl.warnings.push(format!("play item {i}: {warn}"));
        }
        pl.items.push(it);
        o += 2 + l;
        i += 1;
    }
    r.check().map_err(|e| Error::parse(e.to_string()))?;
    let mut sr = Rd::new(b);
    let mut i = 0;
    while i < n_sub && !sr.failed() {
        let l = i64::from(sr.u32(o));
        let sp = parse_sub_path(&mut sr, o + 4);
        if !sr.failed() {
            pl.sub_paths.push(sp);
        }
        o += 4 + l;
        i += 1;
    }
    if let Err(e) = sr.check() {
        pl.warnings.push(format!("sub-paths: {e}"));
    }
    // PlayListMark
    if mark_start > 0 {
        let mut mr = Rd::new(b);
        o = mark_start;
        let mut n_marks = usize::from(mr.u16(o + 4));
        o += 6;
        if n_marks > MAX_MARKS {
            pl.warnings.push(format!("{n_marks} marks is more than a playlist can have; the first {MAX_MARKS} were read"));
            n_marks = MAX_MARKS;
        }
        if o >= 0 && o as usize <= b.len() {
            // One past what fits, so a cut-off table is noticed.
            n_marks = n_marks.min((b.len() - o as usize) / 14 + 1);
        }
        let mut i = 0;
        while i < n_marks && !mr.failed() {
            let m = Mark {
                type_: i32::from(mr.u8(o + 1)),
                item: usize::from(mr.u16(o + 2)),
                time: mr.u32(o + 4),
                pid: mr.u16(o + 8),
                duration: mr.u32(o + 10),
            };
            if !mr.failed() {
                pl.marks.push(m);
            }
            o += 14;
            i += 1;
        }
        if let Err(e) = mr.check() {
            pl.warnings.push(format!("chapter marks: {e}"));
        }
    }
    if ext_start > 0 {
        parse_playlist_extensions(&mut pl, b, ext_start);
    }
    if pl.sub_paths.iter().any(|sp| sp.type_ == 8 || sp.type_ == 9) {
        pl.stereo3d = true;
    }
    Ok(pl)
}

/// Reads the extension data's table of contents and, from it, the extra sub-paths. Damage here
/// costs only what it describes.
fn parse_playlist_extensions(pl: &mut Playlist, b: &[u8], ext_start: i64) {
    let mut r = Rd::new(b);
    if r.u32(ext_start) == 0 {
        return;
    }
    let n = i64::from(r.u8(ext_start + 11));
    let mut o = ext_start + 12;
    let mut i = 0;
    while i < n && i < 32 && !r.failed() {
        let (id1, id2) = (i32::from(r.u16(o)), i32::from(r.u16(o + 2)));
        let at = ext_start + i64::from(r.u32(o + 4));
        let l = i64::from(r.u32(o + 8));
        o += 12;
        if r.failed() {
            break;
        }
        pl.extensions.push(Extension { id1, id2, length: l });
        if id1 == 2 && id2 == 1 {
            pl.stereo3d = true;
        } else if id1 == 2 && id2 == 2 {
            // length (4), count (2), then sub-paths as in the playlist.
            let mut e = Rd::new(b);
            let cnt = i64::from(e.u16(at + 4));
            let mut p = at + 6;
            let mut k = 0;
            while k < cnt && k < 255 && !e.failed() {
                let sl = i64::from(e.u32(p));
                let sp = parse_sub_path(&mut e, p + 4);
                if !e.failed() {
                    if sp.type_ == 8 || sp.type_ == 9 {
                        pl.stereo3d = true;
                    }
                    pl.ext_sub_paths.push(sp);
                }
                p += 4 + sl;
                k += 1;
            }
        } else if id1 == 1 && id2 == 1 && !parse_pip(&mut pl.pip, b, at) {
            pl.warnings.push("picture-in-picture placement: it is damaged, or has more places than a playlist can have".into());
        }
        i += 1;
    }
    if let Err(e) = r.check() {
        pl.warnings.push(format!("extension data: {e}"));
    }
}

/// Reads the picture-in-picture placement table at `at`: its length (4), a count (2), then a header of 14 bytes for
/// each picture in each play item, naming where in the table its places are. False when it was cut short.
fn parse_pip(out: &mut Vec<Pip>, b: &[u8], at: i64) -> bool {
    let mut r = Rd::new(b);
    let n = i64::from(r.u16(at + 4));
    let mut left = MAX_PIP_PLACES;
    for k in 0..n {
        let h = at + 6 + k * 14;
        let flags = r.u16(h + 4);
        let mut p = Pip {
            item: usize::from(r.u16(h)),
            video: usize::from(r.u8(h + 2)),
            timeline: i32::from(flags >> 12),
            luma_key: (flags & 0x0800 != 0).then(|| r.u8(h + 7)),
            places: Vec::new(),
        };
        let from = at + i64::from(r.u32(h + 10));
        let count = i64::from(r.u16(from));
        for i in 0..count {
            if r.failed() || left == 0 {
                return false;
            }
            let o = from + 2 + i * 8;
            let (time, w) = (r.u32(o), r.u32(o + 4));
            let place = PipPlace { time, x: (w >> 20) as u16, y: (w >> 8 & 0xfff) as u16, scale: (w >> 4 & 15) as i32 };
            if !r.failed() {
                p.places.push(place);
            }
            left -= 1;
        }
        if r.failed() || left == 0 {
            return false;
        }
        left -= 1;
        out.push(p);
    }
    !r.failed()
}

/// Reads a play item from a reader that starts at its clip name. `budget` is how many more
/// streams the playlist may keep.
fn parse_play_item(r: &Rd<'_>, cache: &mut StnCache, budget: usize) -> (PlayItem, String) {
    let mut r = r.clone();
    r.err = None;
    let r = &mut r;
    let o = 0;
    let mut it = PlayItem { clip: r.str(o, 5), codec: r.str(o + 5, 4), ..Default::default() };
    let flags = r.u16(o + 9);
    let multi = flags & 0x10 != 0;
    it.connection_condition = i32::from(flags & 15);
    it.stc_id = i32::from(r.u8(o + 11));
    it.in_ = r.u32(o + 12);
    it.out = r.u32(o + 16);
    it.uo_mask = r.u64(o + 20);
    it.random_access = r.u8(o + 28) & 0x80 == 0;
    it.still_mode = i32::from(r.u8(o + 29));
    it.still_time = i32::from(r.u16(o + 30));
    it.angles = vec![AngleClip { clip: it.clip.clone(), codec: it.codec.clone(), stc_id: it.stc_id }];
    let mut p = o + 32;
    // From here on a short or damaged item keeps what was read.
    let mut t = Rd::new(r.b);
    if multi {
        let n = i64::from(t.u8(p));
        let af = t.u8(p + 1);
        it.different_audios = af & 2 != 0;
        it.seamless_angles = af & 1 != 0;
        p += 2;
        let mut k = 1;
        while k < n && !t.failed() {
            if k < 10 {
                // the format allows nine angles
                let a = AngleClip { clip: t.str(p, 5), codec: t.str(p + 5, 4), stc_id: i32::from(t.u8(p + 9)) };
                if !t.failed() {
                    it.angles.push(a);
                }
            }
            p += 10;
            k += 1;
        }
    }
    if t.failed() {
        return (it, "its angle table is cut short".into());
    }
    // STN table: its own length says where it ends.
    let stn_len = i64::from(t.u16(p));
    if t.failed() {
        return (it, "it has no stream table".into());
    }
    // A table whose length is believable is read inside it and shared with every other item that
    // has the same bytes.
    let tab: Arc<StnTable>;
    if t.fits(p, 2 + stn_len) && stn_len <= 1 << 16 {
        let raw = t.at(p, 2 + stn_len);
        match cache.m.get(raw.b).filter(|c| c.count <= budget) {
            Some(c) => tab = c.clone(),
            None => {
                let parsed = Arc::new(parse_stn(&raw, budget));
                if !parsed.full {
                    cache.m.insert(raw.b.to_vec(), parsed.clone());
                    cache.streams += parsed.count;
                }
                tab = parsed;
            }
        }
    } else {
        let mut parsed = parse_stn(&t.rest(p), budget);
        if parsed.warn.is_empty() {
            parsed.warn = "its stream table's length is wrong".into();
        }
        tab = Arc::new(parsed);
    }
    it.video = tab.video.clone();
    it.audio = tab.audio.clone();
    it.pg = tab.pg.clone();
    it.ig = tab.ig.clone();
    it.sec_audio = tab.sec_audio.clone();
    it.sec_video = tab.sec_video.clone();
    it.pip_pg = tab.pip_pg.clone();
    it.dv = tab.dv.clone();
    (it, tab.warn.clone())
}

/// Reads a stream table from a reader that starts at its length.
fn parse_stn(r: &Rd<'_>, budget: usize) -> StnTable {
    let mut r = r.clone();
    r.err = None;
    let r = &mut r;
    let mut tab = StnTable::default();
    let mut counts = [0usize; 8];
    for (k, c) in counts.iter_mut().enumerate() {
        *c = usize::from(r.u8(4 + k as i64));
    }
    if r.failed() {
        tab.warn = "its stream table is cut short".into();
        return tab;
    }
    let budget = budget.min(MAX_STREAMS_PER_ITEM);
    let mut q: i64 = 16;
    let mut full = false;
    let mut count = 0usize;
    // The table's own order: picture-in-picture subtitles follow the subtitles, and secondary
    // streams carry lists of what they go with.
    let mut read = |r: &mut Rd<'_>, kind: &'static str, n: usize, refs: u8| -> Streams {
        let mut out = Vec::new();
        let mut k = 0;
        while k < n && !r.failed() {
            let (mut s, next) = parse_stream(r, q, kind);
            q = next;
            for i in 0..refs {
                let n = i64::from(r.u8(q));
                let list = r.bytes(q + 2, n).to_vec();
                if i == 0 {
                    s.with_audio = list;
                } else {
                    s.with_pg = list;
                }
                q += 2 + n + (n & 1);
            }
            if r.failed() {
                break;
            }
            k += 1;
            if count >= budget {
                full = true;
                continue;
            }
            count += 1;
            out.push(s);
        }
        out.into()
    };
    tab.video = read(r, "video", counts[0], 0);
    tab.audio = read(r, "audio", counts[1], 0);
    tab.pg = read(r, "pg", counts[2], 0);
    tab.pip_pg = read(r, "pip-pg", counts[6], 0);
    tab.ig = read(r, "ig", counts[3], 0);
    tab.sec_audio = read(r, "sec-audio", counts[4], 1);
    tab.sec_video = read(r, "sec-video", counts[5], 2);
    tab.dv = read(r, "dv", counts[7], 0);
    tab.count = count;
    if r.failed() {
        tab.warn = "its stream table is cut short; the streams before the damage were kept".into();
    } else if full {
        tab.full = true;
        tab.warn = "it lists more streams than a play item can have; the rest were left out".into();
    }
    tab
}

/// Reads a stream entry and its attributes; returns the stream and the offset after them.
fn parse_stream(r: &mut Rd<'_>, mut o: i64, kind: &'static str) -> (Stream, i64) {
    let mut s = Stream { kind, ..Default::default() };
    let el = i64::from(r.u8(o));
    s.entry_type = i32::from(r.u8(o + 1));
    match s.entry_type {
        1 => s.pid = r.u16(o + 2),
        2 | 4 => {
            s.sub_path = usize::from(r.u8(o + 2));
            s.sub_clip = usize::from(r.u8(o + 3));
            s.pid = r.u16(o + 4);
        }
        3 => {
            s.sub_path = usize::from(r.u8(o + 2));
            s.pid = r.u16(o + 3);
        }
        _ => {}
    }
    o += 1 + el;
    let al = i64::from(r.u8(o));
    s.coding = r.u8(o + 1);
    let a = o + 2;
    match s.coding {
        0x01 | 0x02 | 0x1b | 0x20 | 0x24 | 0xea => {
            s.format = i32::from(r.u8(a) >> 4);
            s.rate = i32::from(r.u8(a) & 15);
            if s.coding == 0x24 && al >= 4 {
                s.dynamic_range = i32::from(r.u8(a + 1) >> 4);
                s.color_space = i32::from(r.u8(a + 1) & 15);
                s.hdr10_plus = r.u8(a + 2) & 0x40 != 0;
            }
        }
        0x03 | 0x04 | 0x80 | 0x81 | 0x82 | 0x83 | 0x84 | 0x85 | 0x86 | 0xa1 | 0xa2 => {
            s.format = i32::from(r.u8(a) >> 4);
            s.rate = i32::from(r.u8(a) & 15);
            s.lang = r.str(a + 1, 3);
        }
        0x90 | 0x91 => s.lang = r.str(a, 3),
        0x92 => {
            s.char_code = i32::from(r.u8(a));
            s.lang = r.str(a + 1, 3);
        }
        _ => {}
    }
    (s, o + 1 + al)
}

fn parse_sub_path(r: &mut Rd<'_>, o: i64) -> SubPath {
    let mut sp = SubPath { type_: i32::from(r.u8(o + 1)), repeat: r.u16(o + 2) & 1 != 0, items: Vec::new() };
    let n = i64::from(r.u8(o + 5));
    let mut p = o + 6;
    let mut i = 0;
    while i < n && i < 255 && !r.failed() {
        let l = i64::from(r.u16(p));
        let q = p + 2;
        let mut it = SubPlayItem { clip: r.str(q, 5), codec: r.str(q + 5, 4), ..Default::default() };
        let w = r.u32(q + 9);
        it.connection_condition = i32::try_from(w >> 1).unwrap_or(0) & 15;
        let multi = w & 1 != 0;
        it.stc_id = i32::from(r.u8(q + 13));
        it.in_ = r.u32(q + 14);
        it.out = r.u32(q + 18);
        it.sync_item = usize::from(r.u16(q + 22));
        it.sync_start = r.u32(q + 24);
        if multi {
            let m = i64::from(r.u8(q + 28));
            let mut e = q + 30;
            let mut k = 1;
            while k < m && k < 10 && !r.failed() {
                it.multi_clips.push(AngleClip { clip: r.str(e, 5), codec: r.str(e + 5, 4), stc_id: i32::from(r.u8(e + 9)) });
                e += 10;
                k += 1;
            }
        }
        sp.items.push(it);
        p += 2 + l;
        i += 1;
    }
    sp
}
