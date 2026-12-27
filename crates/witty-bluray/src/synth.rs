// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A synthetic BDMV generator. No commercial disc may be kept as a test fixture, so the patterns
//! such discs use are written here from their description: structurally valid index.bdmv,
//! MovieObject.bdmv, .mpls and .clpi files (with entry-point maps), and stream files that are
//! either described (a size and a place on the disc, for the in-memory source) or written out
//! small with valid packets (for a folder or an image).
//!
//! A `SynDisc` can be opened three ways: `source()` gives an in-memory `Source` whose stream
//! files have the sizes and disc positions the clips claim, with no bytes behind them;
//! `write_folder()` writes a BDMV folder; and `write_udf_image()` writes a UDF 2.50 image.
//!
//! Also here: the byte-level builders for single structures (`build_index`, `build_mobj`,
//! `build_mpls`, `build_clip`), the `Fx*` fixtures (discs written out as folders) and the helper
//! functions the ported tests share. Every helper that fails panics, as a test would fail.

#![allow(missing_docs)]

use crate::bytes::ticks45;
use crate::clpi::STCSequence;
use crate::index::{IndexObject, ObjectKind};
use crate::mobj::{Command, MovieObject};
use crate::mpls::{Mark, Pip, Playlist};
use crate::open::{Disc, FileExtent, Source, open, open_source};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use witty_isofs::Image;

/// 45 kHz ticks per second.
pub const SEC: u32 = 45000;

/// Gives clips a believable size: about 24 Mbit/s.
pub const SYN_BYTES_PER_SEC: u32 = 3 << 20;

// ---------------------------------------------------------------- small helpers

/// Two bytes, big-endian.
/// The Java the tests that run one use, as [`crate::bdj::Java::for_test`] takes it: `WMS_TEST_JAVA`, else `JAVA_HOME`,
/// else the runtime `scripts/java-runtime.sh` made for this machine in this repository. Empty when there is none.
pub fn test_java() -> String {
    let named = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let Some(j) = named("WMS_TEST_JAVA").or_else(|| named("JAVA_HOME")) {
        return j;
    }
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../bundled/{}-{arch}/java", std::env::consts::OS));
    if made.join("bin").is_dir() { made.display().to_string() } else { String::new() }
}

pub fn be16(v: usize) -> Vec<u8> {
    vec![(v >> 8) as u8, v as u8]
}

/// Four bytes, big-endian.
pub fn be32(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

/// Joins byte strings.
pub fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_be_bytes());
}

fn copy_at(b: &mut [u8], at: usize, s: &[u8]) {
    b[at..at + s.len()].copy_from_slice(s);
}

/// A small deterministic random source (xorshift64*), so a scenario is the same on every run.
#[derive(Debug, Clone)]
pub struct Rnd(u64);

impl Rnd {
    /// A source from a seed.
    pub fn new(seed: i64) -> Self {
        Rnd((seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x2545_f491_4f6c_dd1d | 1)
    }

    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// 0..n.
    pub fn intn(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    /// 0.0..1.0.
    pub fn float64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A random order of 0..n.
    pub fn perm(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        self.shuffle(&mut v);
        v
    }

    /// Shuffles a slice.
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.intn(i + 1);
            v.swap(i, j);
        }
    }
}

/// A folder removed again when dropped.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    /// A new empty folder under the system's temporary folder (or `WITTYBLURAY_TMP`).
    pub fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("WITTYBLURAY_TMP").map_or_else(std::env::temp_dir, PathBuf::from);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let p = base.join(format!("wittybluray-test-{}-{}-{nanos}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&p).expect("a temporary folder");
        TempDir(p)
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Default for TempDir {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An opened disc together with the folder it was written to.
#[derive(Debug)]
pub struct TempDisc {
    /// The disc.
    pub disc: Disc,
    /// The folder (removed when this is dropped).
    pub dir: TempDir,
}

impl std::ops::Deref for TempDisc {
    type Target = Disc;
    fn deref(&self) -> &Disc {
        &self.disc
    }
}

impl std::ops::DerefMut for TempDisc {
    fn deref_mut(&mut self) -> &mut Disc {
        &mut self.disc
    }
}

fn write_file(dir: &Path, name: &str, data: &[u8]) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().expect("a parent")).expect("a folder");
    std::fs::write(p, data).expect("a file");
}

// ---------------------------------------------------------------- single structures

fn index_entry(o: &IndexObject, access: u8) -> Vec<u8> {
    let mut b = vec![0u8; 12];
    b[0] = (o.kind as u8) << 6 | access << 4;
    match o.kind {
        ObjectKind::Hdmv => put16(&mut b, 6, o.movie_object as u16),
        ObjectKind::Bdj => {
            b[4] = 3 << 6;
            let n = o.bdj_name.len().min(6);
            copy_at(&mut b, 6, &o.bdj_name.as_bytes()[..n]);
        }
        ObjectKind::None => {}
    }
    b
}

/// Writes an index.bdmv.
pub fn build_index(version: &str, first: &IndexObject, top: &IndexObject, titles: &[IndexObject]) -> Vec<u8> {
    let mut head = vec![0u8; 78];
    copy_at(&mut head, 0, format!("INDX{version}").as_bytes());
    put32(&mut head, 8, 78);
    put32(&mut head, 40, 34); // AppInfoBDMV's length
    let mut body = cat(&[&[0u8; 4], &index_entry(first, 0), &index_entry(top, 0), &be16(titles.len())]);
    for t in titles {
        body.extend(index_entry(t, 0));
    }
    let l = body.len() - 4;
    put32(&mut body, 0, l as u32);
    head.extend(body);
    head
}

/// Writes a MovieObject.bdmv.
pub fn build_mobj(objs: &[MovieObject]) -> Vec<u8> {
    let mut b = vec![0u8; 40];
    copy_at(&mut b, 0, b"MOBJ0200");
    b.extend([0u8; 8]);
    b.extend(be16(objs.len()));
    for o in objs {
        let mut f = 0;
        if o.resume_intention {
            f |= 0x8000;
        }
        if o.menu_call_mask {
            f |= 0x4000;
        }
        b.extend(be16(f));
        b.extend(be16(o.commands.len()));
        for c in &o.commands {
            b.extend(cat(&[&be32(c.op), &be32(c.dst), &be32(c.src)]));
        }
    }
    b
}

/// One play item for `build_mpls`.
#[derive(Debug, Clone, Default)]
pub struct TestItem {
    pub clip: String,
    pub in_: u32,
    pub out: u32,
    pub still: u8,
    pub secs: usize,
    pub audio: Vec<u16>,
    pub stc: u8,
}

/// Writes a small .mpls.
pub fn build_mpls(playback: u8, count: u16, items: &[TestItem], marks: &[Mark]) -> Vec<u8> {
    // Header and AppInfoPlayList, 58 bytes; the playlist follows.
    let mut head = vec![0u8; 58];
    copy_at(&mut head, 0, b"MPLS0200");
    head[45] = playback;
    put16(&mut head, 46, count);
    put32(&mut head, 8, 58);
    let mut list = vec![0u8; 6];
    list.extend(be16(items.len()));
    list.extend([0, 0]);
    for it in items {
        let mut pi = Vec::new();
        pi.extend(format!("{}M2TS", it.clip).as_bytes());
        pi.extend([0, 1, it.stc]);
        pi.extend(cat(&[&be32(it.in_), &be32(it.out)]));
        pi.extend([0u8; 8]); // UO mask
        pi.extend([0, it.still]);
        pi.extend(be16(it.secs));
        // STN table: a video stream and the audio streams.
        let mut stn = vec![0u8; 16];
        stn[4] = 1;
        stn[5] = it.audio.len() as u8;
        stn.extend([9, 1, 0x10, 0x11, 0, 0, 0, 0, 0, 0, 5, 0x1b, 0x61, 0, 0, 0]);
        for pid in &it.audio {
            stn.extend([9, 1, (pid >> 8) as u8, *pid as u8, 0, 0, 0, 0, 0, 0, 5, 0x81, 0x31, b'e', b'n', b'g']);
        }
        let l = stn.len() - 2;
        put16(&mut stn, 0, l as u16);
        pi.extend(stn);
        list.extend(be16(pi.len()));
        list.extend(pi);
    }
    let mark_start = 58 + list.len();
    put32(&mut head, 12, mark_start as u32);
    let mut out = head;
    out.extend(list);
    out.extend([0u8; 4]);
    out.extend(be16(marks.len()));
    for m in marks {
        let mut e = vec![0u8; 14];
        e[1] = m.type_ as u8;
        put16(&mut e, 2, m.item as u16);
        put32(&mut e, 4, m.time);
        out.extend(e);
    }
    out
}

/// Writes clip information with its time bases.
pub fn build_clip(packets: u32, stcs: &[STCSequence]) -> Vec<u8> {
    let mut b = vec![0u8; 60];
    copy_at(&mut b, 0, b"HDMV0200");
    b[46] = 1;
    b[47] = 1;
    put32(&mut b, 56, packets);
    put32(&mut b, 8, 60);
    let mut seq = cat(&[&[0u8; 5], &[1], &[0u8; 4], &[stcs.len() as u8, 0]]);
    for s in stcs {
        seq.extend(cat(&[&be16(usize::from(s.pcr_pid)), &be32(s.start_spn), &be32(s.start), &be32(s.end)]));
    }
    b.extend(&seq);
    let prog = 60 + seq.len();
    put32(&mut b, 12, prog as u32);
    b.extend([0u8; 6]);
    b
}

/// Lays files out in a temporary folder.
pub fn write_disc(files: &BTreeMap<String, Vec<u8>>) -> TempDir {
    let dir = TempDir::new();
    for (name, data) in files {
        write_file(dir.path(), name, data);
    }
    dir
}

/// `n` source packets with valid sync bytes.
pub fn stream(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n * 192];
    for i in 0..n {
        b[i * 192 + 4] = 0x47;
    }
    b
}

/// An HDMV index entry.
pub fn hdmv(n: usize) -> IndexObject {
    IndexObject { kind: ObjectKind::Hdmv, movie_object: n, ..Default::default() }
}

/// PLAY_PL n.
pub fn play(n: u32) -> Command {
    Command { op: 0x2280_0000, dst: n, src: 0 }
}

/// JUMP_TITLE n.
pub fn jump_title(n: u32) -> Command {
    Command { op: 0x2181_0000, dst: n, src: 0 }
}

/// JUMP_OBJECT n.
pub fn jump_object(n: u32) -> Command {
    Command { op: 0x2180_0000, dst: n, src: 0 }
}

/// MOVE GPRn, v.
pub fn move_(gpr: u32, v: u32) -> Command {
    Command { op: 0x5040_0001, dst: gpr, src: v }
}

/// A small disc written to a folder and opened: two clips of 100 s, the given playlists (by
/// file name, without extension) and movie objects.
pub fn simple_disc(objs: &[MovieObject], pls: &BTreeMap<String, Vec<u8>>, titles: &[IndexObject]) -> TempDisc {
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    files.insert("BDMV/index.bdmv".into(), build_index("0200", &hdmv(0), &hdmv(1), titles));
    files.insert("BDMV/MovieObject.bdmv".into(), build_mobj(objs));
    for (n, b) in pls {
        files.insert(format!("BDMV/PLAYLIST/{n}.mpls"), b.clone());
    }
    let stc = STCSequence { id: 0, start: 45000, end: 45000 * 100, ..Default::default() };
    files.insert("BDMV/CLIPINF/00001.clpi".into(), build_clip(32, &[stc]));
    files.insert("BDMV/CLIPINF/00002.clpi".into(), build_clip(32, &[stc]));
    files.insert("BDMV/STREAM/00001.m2ts".into(), stream(32));
    files.insert("BDMV/STREAM/00002.m2ts".into(), stream(32));
    let dir = write_disc(&files);
    let disc = open(dir.path()).expect("a disc");
    TempDisc { disc, dir }
}

/// The play item most small tests use.
pub fn one_item() -> Vec<TestItem> {
    vec![TestItem { clip: "00001".into(), in_: 45000, out: 45000 * 11, audio: vec![0x1100, 0x1101], ..Default::default() }]
}

// ---------------------------------------------------------------- the synthetic disc

/// One clip of a synthetic disc.
#[derive(Debug, Clone, Default)]
pub struct SynClip {
    pub name: String,
    /// 45 kHz.
    pub start: u32,
    /// 45 kHz.
    pub end: u32,
    pub packets: u32,
    /// The stream file's size: 0 means "what the clip says" (packets * 192), -1 no file, -2 an
    /// empty file, anything else that many bytes.
    pub size: i64,
    /// Where it lies on the disc (in-memory source and image order).
    pub offset: i64,
    /// Video: 0x1b H.264, 0x24 HEVC.
    pub coding: u8,
    /// 6 = 1080p, 8 = 2160p.
    pub format: i32,
    /// An entry point every so many seconds; 0 = none.
    pub ep_sec: i32,
}

impl SynClip {
    /// The stream file's size in bytes.
    pub fn file_size(&self) -> i64 {
        match self.size {
            0 => i64::from(self.packets) * 192,
            -2 => 0,
            n => n,
        }
    }
}

/// One play item of a synthetic playlist.
#[derive(Debug, Clone, Default)]
pub struct SynItem {
    pub clip: String,
    pub in_: u32,
    pub out: u32,
    pub stc: i32,
    /// Connection condition; 0 = 1.
    pub cc: i32,
    pub audio: Vec<String>,
    pub pg: Vec<String>,
    pub angles: Vec<String>,
    /// An interactive graphics (menu) stream.
    pub ig: bool,
    /// Audio streams kept in a sub-path: the sub-path's index and the language of each.
    pub sub_audio: Vec<(usize, String)>,
    /// The languages of picture in picture's own subtitles, in the item's clip.
    pub pip_pg: Vec<String>,
    /// Secondary audio streams.
    pub sec_audio: Vec<SynSecond>,
    /// Secondary video streams.
    pub sec_video: Vec<SynSecond>,
}

/// A synthetic item's secondary stream.
#[derive(Debug, Clone, Default)]
pub struct SynSecond {
    pub pid: u16,
    /// The sub-path it lies in; none for one in the item's own clip.
    pub sub: Option<usize>,
    /// The audio streams it goes with, from 0.
    pub with: Vec<u8>,
    /// The subtitles a picture goes with, from 0, the picture's own counted on after the film's.
    pub with_pg: Vec<u8>,
}

/// One stretch of a clip in a synthetic sub-path.
#[derive(Debug, Clone, Default)]
pub struct SynSubItem {
    pub clip: String,
    pub in_: u32,
    pub out: u32,
    pub stc: i32,
    /// The play item it goes with, and the time in that item's clip.
    pub sync: (u16, u32),
}

/// A synthetic playlist's sub-path.
#[derive(Debug, Clone, Default)]
pub struct SynSubPath {
    /// 2 = the audio of a browsable slideshow.
    pub type_: i32,
    pub repeat: bool,
    pub items: Vec<SynSubItem>,
}

/// A synthetic playlist.
#[derive(Debug, Clone, Default)]
pub struct SynPlaylist {
    pub items: Vec<SynItem>,
    pub marks: Vec<Mark>,
    /// A 3D stream table in the extension data, and a dependent-view sub-path there.
    pub ss: bool,
    /// HEVC dynamic range: 1 HDR10, 2 Dolby Vision.
    pub hdr: i32,
    pub hdr_plus: bool,
    /// A Dolby Vision enhancement-layer stream.
    pub dv: bool,
    /// Sub-paths, after the play items.
    pub sub_paths: Vec<SynSubPath>,
    /// Where second pictures lie, in the extension data (not together with `ss`).
    pub pip: Vec<Pip>,
}

/// A synthetic disc being put together.
#[derive(Debug, Clone)]
pub struct SynDisc {
    pub version: String,
    pub first: IndexObject,
    pub top: IndexObject,
    pub titles: Vec<IndexObject>,
    pub objs: Vec<MovieObject>,
    pub clips: BTreeMap<String, SynClip>,
    /// Clips in the order they lie on the disc.
    pub order: Vec<String>,
    pub playlists: BTreeMap<i32, SynPlaylist>,
    /// Any other file, by path.
    pub extra: BTreeMap<String, Vec<u8>>,
    /// Write neither index.bdmv nor MovieObject.bdmv.
    pub no_program: bool,
    /// The in-memory source gives each stream file a path of its own, as a folder of files does,
    /// so where clips lie is unknown.
    pub folder_like: bool,
    pub rnd: Rnd,
    pub next_off: i64,
}

/// What on a synthetic disc tells the film's clip order.
#[derive(Debug, Clone, Copy, Default)]
pub struct Evidence {
    /// The clock runs through the clips (one encode cut up).
    pub carry: bool,
    /// The clips lie on the disc in playing order.
    pub layout: bool,
    /// The clip numbers rise in playing order.
    pub numbered: bool,
}

/// A fresh synthetic disc.
pub fn new_syn(seed: i64) -> SynDisc {
    SynDisc {
        version: "0200".into(),
        first: hdmv(0),
        top: hdmv(0),
        titles: Vec::new(),
        objs: vec![MovieObject::default()],
        clips: BTreeMap::new(),
        order: Vec::new(),
        playlists: BTreeMap::new(),
        extra: BTreeMap::new(),
        no_program: false,
        folder_like: false,
        rnd: Rnd::new(seed),
        next_off: 64 << 20,
    }
}

fn syn_stream(coding: u8, pid: u16, attrs: &[u8]) -> Vec<u8> {
    let mut b = vec![9, 1, (pid >> 8) as u8, pid as u8, 0, 0, 0, 0, 0, 0, 5, coding];
    b.extend(attrs);
    while b.len() < 16 {
        b.push(0);
    }
    b
}

/// A stream entry that names a sub-path (entry type 2) instead of a stream in the play item's clip.
fn syn_sub_stream(coding: u8, pid: u16, sub_path: usize, attrs: &[u8]) -> Vec<u8> {
    let mut b = syn_stream(coding, pid, attrs);
    b[1] = 2;
    b[2] = sub_path as u8;
    b[3] = 0;
    b[4] = (pid >> 8) as u8;
    b[5] = pid as u8;
    b
}

impl SynDisc {
    /// Adds a clip of the given length whose clock starts at `start` (45 kHz), laid on the disc
    /// after every clip added before it.
    pub fn add_clip(&mut self, name: &str, start: u32, seconds: f64) -> &mut SynClip {
        let ticks = (seconds * f64::from(SEC)) as u32;
        let mut size = (seconds * f64::from(SYN_BYTES_PER_SEC)) as i64 / 192 * 192;
        if size < 192 * 32 {
            size = 192 * 32;
        }
        let c = SynClip {
            name: name.into(),
            start,
            end: start.wrapping_add(ticks),
            packets: (size / 192) as u32,
            offset: self.next_off,
            coding: 0x1b,
            format: 6,
            ..Default::default()
        };
        self.next_off += size + (1 << 20);
        self.order.push(name.into());
        self.clips.insert(name.into(), c);
        self.clips.get_mut(name).expect("the clip just added")
    }

    /// Adds a browsable slideshow, playlist `num`: a picture clip whose music lies in a sub-path of
    /// its own (a clip of `music_sec` seconds), that plays again when it ends if `repeat`. Returns the
    /// picture's clip name and the music's.
    pub fn slideshow(&mut self, num: i32, music_sec: f64, repeat: bool) -> (String, String) {
        let names = self.free_names(2);
        self.add_clip(&names[0], 10 * SEC, 60.0);
        self.add_clip(&names[1], 10 * SEC, music_sec);
        let mut item = self.item(&names[0]);
        item.audio.clear();
        item.pg.clear();
        item.sub_audio = vec![(0, "eng".into())];
        let m = &self.clips[&names[1]];
        let sub = SynSubItem { clip: names[1].clone(), in_: m.start, out: m.end, ..Default::default() };
        self.pl(
            num,
            SynPlaylist { items: vec![item], sub_paths: vec![SynSubPath { type_: 2, repeat, items: vec![sub] }], ..Default::default() },
        );
        (names[0].clone(), names[1].clone())
    }

    /// Plays a whole clip.
    pub fn item(&self, name: &str) -> SynItem {
        let c = &self.clips[name];
        SynItem {
            clip: name.into(),
            in_: c.start,
            out: c.end,
            audio: vec!["eng".into(), "fra".into()],
            pg: vec!["eng".into()],
            ..Default::default()
        }
    }

    /// Play items for several clips.
    pub fn items(&self, names: &[&str]) -> Vec<SynItem> {
        names.iter().map(|n| self.item(n)).collect()
    }

    /// Play items for several clips, by owned names.
    pub fn items_of(&self, names: &[String]) -> Vec<SynItem> {
        names.iter().map(|n| self.item(n)).collect()
    }

    /// Sets playlist `n`.
    pub fn pl(&mut self, n: i32, p: SynPlaylist) -> &mut SynPlaylist {
        self.playlists.insert(n, p);
        self.playlists.get_mut(&n).expect("the playlist just added")
    }

    /// Returns `n` clip names not yet used, in an order that says nothing about the order they
    /// are asked for in.
    pub fn free_names(&mut self, n: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        while out.len() < n {
            let name = format!("{:05}", 100 + self.rnd.intn(89000));
            if self.clips.contains_key(&name) || out.contains(&name) {
                continue;
            }
            out.push(name);
        }
        out
    }

    /// Writes the playlist as an .mpls.
    pub fn mpls(&self, p: &SynPlaylist) -> Vec<u8> {
        let mut head = vec![0u8; 58];
        copy_at(&mut head, 0, format!("MPLS{}", self.version).as_bytes());
        head[45] = 1;
        put32(&mut head, 8, 58);
        let mut list = cat(&[&[0u8; 6], &be16(p.items.len()), &be16(p.sub_paths.len())]);
        for it in &p.items {
            let cc = if it.cc == 0 { 1 } else { it.cc };
            let mut flags = cc as usize;
            if !it.angles.is_empty() {
                flags |= 0x10;
            }
            let mut pi = cat(&[
                format!("{}M2TS", it.clip).as_bytes(),
                &be16(flags),
                &[it.stc as u8],
                &be32(it.in_),
                &be32(it.out),
                &[0u8; 8],
                &[0, 0],
                &be16(0),
            ]);
            if !it.angles.is_empty() {
                pi.extend([(it.angles.len() + 1) as u8, 0]);
                for a in &it.angles {
                    pi.extend(cat(&[format!("{a}M2TS").as_bytes(), &[0]]));
                }
            }
            let mut stn = vec![0u8; 16];
            stn[4] = 1;
            stn[5] = (it.audio.len() + it.sub_audio.len()) as u8;
            stn[6] = it.pg.len() as u8;
            if it.ig {
                stn[7] = 1;
            }
            stn[8] = it.sec_audio.len() as u8;
            stn[9] = it.sec_video.len() as u8;
            stn[10] = it.pip_pg.len() as u8;
            if p.dv {
                stn[11] = 1;
            }
            let (coding, format) = self.clips.get(&it.clip).map_or((0x1b, 6), |c| (c.coding, c.format));
            let mut video = vec![(format << 4 | 1) as u8, (p.hdr << 4 | 2) as u8, 0];
            if p.hdr_plus {
                video[2] = 0x40;
            }
            stn.extend(syn_stream(coding, 0x1011, &video));
            for (k, l) in it.audio.iter().enumerate() {
                let l = l.as_bytes();
                stn.extend(syn_stream(0x81, 0x1100 + k as u16, &[0x61, l[0], l[1], l[2]]));
            }
            for (k, (sp, l)) in it.sub_audio.iter().enumerate() {
                let l = l.as_bytes();
                stn.extend(syn_sub_stream(0x81, 0x1100 + (it.audio.len() + k) as u16, *sp, &[0x61, l[0], l[1], l[2]]));
            }
            for (k, l) in it.pg.iter().chain(&it.pip_pg).enumerate() {
                let l = l.as_bytes();
                stn.extend(syn_stream(0x90, 0x1200 + k as u16, &[l[0], l[1], l[2]]));
            }
            if it.ig {
                stn.extend(syn_stream(0x91, 0x1400, b"eng"));
            }
            let second = |s: &SynSecond, coding: u8, attrs: &[u8]| {
                let mut b = match s.sub {
                    Some(n) => syn_sub_stream(coding, s.pid, n, attrs),
                    None => syn_stream(coding, s.pid, attrs),
                };
                b.extend([s.with.len() as u8, 0]);
                b.extend(&s.with);
                b.extend(vec![0; s.with.len() % 2]);
                b
            };
            for s in &it.sec_audio {
                stn.extend(second(s, 0xa1, &[0x31, b'e', b'n', b'g']));
            }
            for s in &it.sec_video {
                stn.extend(second(s, 0x1b, &[0x11])); // 480i
                stn.extend([s.with_pg.len() as u8, 0]);
                stn.extend(&s.with_pg);
                stn.extend(vec![0; s.with_pg.len() % 2]);
            }
            if p.dv {
                stn.extend(syn_stream(0x24, 0x1015, &[0x81, 0x22, 0]));
            }
            let l = stn.len() - 2;
            put16(&mut stn, 0, l as u16);
            pi.extend(stn);
            list.extend(be16(pi.len()));
            list.extend(pi);
        }
        for sp in &p.sub_paths {
            let mut body = vec![0u8, sp.type_ as u8, 0, u8::from(sp.repeat), 0, sp.items.len() as u8];
            for it in &sp.items {
                let item = cat(&[
                    format!("{}M2TS", it.clip).as_bytes(),
                    &be32(1 << 1), // connection condition 1, one clip
                    &[it.stc as u8],
                    &be32(it.in_),
                    &be32(it.out),
                    &be16(usize::from(it.sync.0)),
                    &be32(it.sync.1),
                ]);
                body.extend(be16(item.len()));
                body.extend(item);
            }
            list.extend(be32(body.len() as u32));
            list.extend(body);
        }
        let l = list.len() - 4;
        put32(&mut list, 0, l as u32);
        let mark_start = 58 + list.len();
        put32(&mut head, 12, mark_start as u32);
        let mut marks = cat(&[&[0u8; 4], &be16(p.marks.len())]);
        for m in &p.marks {
            let mut e = vec![0u8; 14];
            e[1] = m.type_ as u8;
            put16(&mut e, 2, m.item as u16);
            put32(&mut e, 4, m.time);
            put16(&mut e, 8, 0xffff);
            marks.extend(e);
        }
        let l = marks.len() - 4;
        put32(&mut marks, 0, l as u32);
        let mut out = cat(&[&head, &list, &marks]);
        if !p.pip.is_empty() {
            // Extension data: a picture-in-picture placement table (ID 1,1).
            let n = out.len() as u32;
            put32(&mut out, 16, n);
            let (mut heads, mut places) = (Vec::new(), Vec::new());
            for x in &p.pip {
                let flags = (x.timeline as usize) << 12 | usize::from(x.luma_key.is_some()) << 11;
                let at = 6 + p.pip.len() * 14 + places.len();
                heads.extend(cat(&[
                    &be16(x.item),
                    &[x.video as u8, 0],
                    &be16(flags),
                    &[0, x.luma_key.unwrap_or(0), 0, 0],
                    &be32(at as u32),
                ]));
                places.extend(be16(x.places.len()));
                for s in &x.places {
                    let w = u32::from(s.x) << 20 | u32::from(s.y) << 8 | (s.scale as u32) << 4;
                    places.extend(cat(&[&be32(s.time), &be32(w)]));
                }
            }
            let table = cat(&[&be32((2 + heads.len() + places.len()) as u32), &be16(p.pip.len()), &heads, &places]);
            let mut ext = cat(&[&be32(0), &be32(24), &[0, 0, 0, 1], &be16(1), &be16(1), &be32(24), &be32(table.len() as u32), &table]);
            let l = ext.len() - 4;
            put32(&mut ext, 0, l as u32);
            out.extend(ext);
        }
        if p.ss {
            // Extension data: a 3D stream table (ID 2,1) and a block of extra sub-paths (ID 2,2)
            // holding one dependent-view sub-path.
            let n = out.len() as u32;
            put32(&mut out, 16, n);
            let mut sub = cat(&[&be32(0), &be16(1), &be32(6), &[0, 8, 0, 0, 0, 0]]);
            let l = sub.len() - 4;
            put32(&mut sub, 0, l as u32);
            let table = [0u8; 8];
            let data_start = 12 + 2 * 12;
            let mut ext = cat(&[
                &be32(0),
                &be32(data_start as u32),
                &[0, 0, 0, 2],
                &be16(2),
                &be16(1),
                &be32(data_start as u32),
                &be32(table.len() as u32),
                &be16(2),
                &be16(2),
                &be32((data_start + table.len()) as u32),
                &be32(sub.len() as u32),
                &table,
                &sub,
            ]);
            let l = ext.len() - 4;
            put32(&mut ext, 0, l as u32);
            out.extend(ext);
        }
        out
    }

    /// Writes a clip's information file.
    pub fn clpi(&self, c: &SynClip) -> Vec<u8> {
        let mut b = vec![0u8; 60];
        copy_at(&mut b, 0, format!("HDMV{}", self.version).as_bytes());
        put32(&mut b, 40, 16);
        b[46] = 1;
        b[47] = 1;
        put32(&mut b, 52, SYN_BYTES_PER_SEC);
        put32(&mut b, 56, c.packets);
        put32(&mut b, 8, 60);
        let mut seq = cat(&[&be32(0), &[0, 1], &be32(0), &[1, 0], &be16(0x1001), &be32(0), &be32(c.start), &be32(c.end)]);
        let l = seq.len() - 4;
        put32(&mut seq, 0, l as u32);
        let mut prog = cat(&[
            &be32(0),
            &[0, 1],
            &be32(0),
            &be16(0x100),
            &[2, 0],
            &be16(0x1011),
            &[6, c.coding, (c.format << 4 | 1) as u8, 0x30, 0x12, 0, 0],
            &be16(0x1100),
            &[5, 0x81, 0x61, b'e', b'n', b'g'],
        ]);
        let l = prog.len() - 4;
        put32(&mut prog, 0, l as u32);
        put32(&mut b, 12, (60 + seq.len()) as u32);
        b = cat(&[&b, &seq, &prog]);
        if c.ep_sec <= 0 {
            // No entry points: the CPI block is there, empty (a reader goes to its address whatever it holds).
            let n = b.len() as u32;
            put32(&mut b, 16, n);
            return cat(&[&b, &be32(0)]);
        }
        // The entry-point map as a disc writes it: a coarse entry whenever the high bits of the
        // time or of the packet number change.
        let mut es: Vec<(u64, u64)> = Vec::new();
        let total = u64::from(c.end.wrapping_sub(c.start));
        let mut t = 0u64;
        while t < total {
            es.push(((u64::from(c.start) + t) * 2, t * u64::from(c.packets) / total));
            t += c.ep_sec as u64 * u64::from(SEC);
        }
        let (mut coarse, mut fine) = (Vec::new(), Vec::new());
        let mut n_coarse = 0u64;
        for (k, e) in es.iter().enumerate() {
            if k == 0 || e.0 >> 19 != es[k - 1].0 >> 19 || e.1 >> 17 != es[k - 1].1 >> 17 {
                coarse.extend(cat(&[&be32((k as u32) << 14 | ((e.0 >> 19) as u32 & 0x3fff)), &be32(e.1 as u32)]));
                n_coarse += 1;
            }
            fine.extend(be32((((e.0 >> 9) & 0x7ff) as u32) << 17 | (e.1 as u32 & 0x1ffff)));
        }
        let v = 1u64 << 34 | n_coarse << 18 | es.len() as u64;
        let body = cat(&[
            &[0, 1],
            &be16(0x1011),
            &be16((v >> 32) as usize),
            &be32(v as u32),
            &be32(14),
            &be32((4 + coarse.len()) as u32),
            &coarse,
            &fine,
        ]);
        let n = b.len() as u32;
        put32(&mut b, 16, n);
        cat(&[&b, &be32((body.len() + 2) as u32), &be16(1), &body])
    }

    /// Returns every file of the disc's program, with a BACKUP copy of each.
    pub fn structures(&self) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut put = |rel: &str, b: Vec<u8>| {
            files.insert(format!("BDMV/BACKUP/{rel}"), b.clone());
            files.insert(format!("BDMV/{rel}"), b);
        };
        if !self.no_program {
            put("index.bdmv", build_index(&self.version, &self.first, &self.top, &self.titles));
            put("MovieObject.bdmv", build_mobj(&self.objs));
        }
        for (n, p) in &self.playlists {
            put(&format!("PLAYLIST/{n:05}.mpls"), self.mpls(p));
        }
        for (n, c) in &self.clips {
            put(&format!("CLIPINF/{n}.clpi"), self.clpi(c));
        }
        for (n, b) in &self.extra {
            files.insert(n.clone(), b.clone());
        }
        files
    }

    /// The disc as an in-memory source. Stream files have a size and a place and no bytes.
    pub fn source(&self) -> MemSource {
        let mut m = MemSource::default();
        for (n, b) in self.structures() {
            m.files.insert(n.to_uppercase(), b);
            m.names.insert(n.to_uppercase(), n);
        }
        for (n, c) in &self.clips {
            if c.size == -1 {
                continue;
            }
            let p = format!("BDMV/STREAM/{n}.m2ts");
            let e = if self.folder_like {
                FileExtent { path: format!("synthetic/{n}.m2ts"), offset: 0, length: c.file_size() }
            } else {
                FileExtent { path: "synthetic.iso".into(), offset: c.offset, length: c.file_size() }
            };
            m.streams.insert(p.to_uppercase(), e);
            m.names.insert(p.to_uppercase(), p);
        }
        m
    }

    /// Opens the disc from memory.
    pub fn open(&self) -> Disc {
        open_source(Box::new(self.source())).expect("the synthetic disc opens")
    }

    /// Writes the disc as a BDMV folder. Stream files are written whole, so the clips must be
    /// small: `shrink()` first.
    pub fn write_folder(&self) -> TempDir {
        let dir = TempDir::new();
        self.write_folder_at(dir.path());
        dir
    }

    /// Writes the disc as a BDMV folder in `dir`.
    pub fn write_folder_at(&self, dir: &Path) {
        for (n, b) in self.structures() {
            write_file(dir, &n, &b);
        }
        for (n, c) in &self.clips {
            if c.size == -1 {
                continue;
            }
            let size = c.file_size();
            assert!(size <= 8 << 20, "clip {n} is {size} bytes: shrink() the disc before writing it out");
            write_file(dir, &format!("BDMV/STREAM/{n}.m2ts"), &stream((size / 192) as usize));
        }
    }

    /// Makes every clip's stream file a few packets long, with clip information to match, so the
    /// disc can be written to a folder or an image.
    pub fn shrink(mut self) -> Self {
        for c in self.clips.values_mut() {
            c.packets = 64;
        }
        self
    }

    // ---- the scenario builders (tests::scenarios)

    /// Adds the reels of a film and returns their names in playing order.
    pub fn film(&mut self, reels: usize, reel_sec: f64, ev: Evidence) -> Vec<String> {
        let mut names = self.free_names(reels);
        if ev.numbered {
            names.sort();
        }
        let mut lens = vec![0.0f64; reels];
        let mut starts = vec![0u32; reels];
        let mut at = 10 * SEC;
        for i in 0..names.len() {
            lens[i] = reel_sec * (0.8 + 0.4 * self.rnd.float64()); // reels of uneven length
            starts[i] = 10 * SEC;
            if ev.carry {
                starts[i] = at;
            }
            at = at.wrapping_add((lens[i] * f64::from(SEC)) as u32);
        }
        let mut order = self.rnd.perm(reels);
        if ev.layout {
            for (i, o) in order.iter_mut().enumerate() {
                *o = i;
            }
        }
        for i in order {
            self.add_clip(&names[i], starts[i], lens[i]).ep_sec = 10;
        }
        names
    }

    /// Returns the names in another order.
    pub fn permuted(&mut self, names: &[String]) -> Vec<String> {
        let mut out = names.to_vec();
        loop {
            self.rnd.shuffle(&mut out);
            if out != names {
                return out;
            }
        }
    }

    /// Adds `n` decoy playlists made from the film's clips, numbered from `from` and skipping
    /// numbers already taken. Kinds: `permute` (the same clips in another order), `repeat` (clips
    /// played again to run longer), `subset` (some clips, shuffled), `dust` (the film with fake
    /// clips of half a second between its reels, shuffled), `missing` (names a clip the disc does
    /// not have).
    pub fn decoys(&mut self, film: &[String], n: usize, from: i32, kinds: &[&str]) {
        let mut dust: Option<Vec<String>> = None;
        let (mut k, mut added) = (0i32, 0usize);
        while added < n {
            let num = from + k;
            k += 1;
            if self.playlists.contains_key(&num) {
                continue;
            }
            let mut names: Vec<String> = Vec::new();
            match kinds[added % kinds.len()] {
                "permute" => names = self.permuted(film),
                "repeat" => {
                    names = self.permuted(film);
                    for _ in 0..film.len() {
                        let i = self.rnd.intn(film.len());
                        names.push(film[i].clone());
                    }
                }
                "subset" => {
                    // Some of the clips, out of order. (In order they would be a shorter cut of
                    // the film, which is what the engine would and should call them.)
                    loop {
                        let p = self.permuted(film);
                        names = p[..p.len().min((film.len() * 2 / 3).max(2))].to_vec();
                        let at: BTreeMap<&str, usize> = film.iter().enumerate().map(|(i, f)| (f.as_str(), i)).collect();
                        let rising = names.windows(2).all(|w| at[w[1].as_str()] > at[w[0].as_str()]);
                        if !rising {
                            break;
                        }
                    }
                }
                "dust" => {
                    if dust.is_none() {
                        let mut d = Vec::new();
                        for nm in self.free_names(8) {
                            self.add_clip(&nm, 10 * SEC, 0.5);
                            d.push(nm);
                        }
                        dust = Some(d);
                    }
                    let dust = dust.as_ref().expect("dust clips");
                    for f in self.permuted(film) {
                        names.push(f);
                        names.push(dust[self.rnd.intn(dust.len())].clone());
                    }
                }
                "missing" => {
                    names = film.to_vec();
                    let i = self.rnd.intn(names.len());
                    names[i] = "99999".into();
                }
                _ => {}
            }
            let mut items = Vec::new();
            for nm in &names {
                if !self.clips.contains_key(nm) {
                    items.push(SynItem {
                        clip: nm.clone(),
                        in_: 10 * SEC,
                        out: 700 * SEC,
                        audio: vec!["eng".into(), "fra".into()],
                        pg: vec!["eng".into()],
                        ..Default::default()
                    });
                    continue;
                }
                items.push(self.item(nm));
            }
            let marks = syn_chapters(&items, 600.0);
            self.pl(num, SynPlaylist { items, marks, ..Default::default() });
            added += 1;
        }
    }

    /// Adds the film's playlist.
    pub fn feature(&mut self, num: i32, film: &[String]) -> &mut SynPlaylist {
        let mut items = self.items_of(film);
        for it in items.iter_mut().skip(1) {
            it.cc = 5;
        }
        let marks = syn_chapters(&items, 600.0);
        self.pl(num, SynPlaylist { items, marks, ..Default::default() })
    }

    /// Adds a trailer and a featurette.
    pub fn extras(&mut self, from: i32) {
        self.add_clip("00001", 10 * SEC, 150.0);
        self.add_clip("00002", 10 * SEC, 780.0);
        let (a, b) = (self.items(&["00001"]), self.items(&["00002"]));
        self.pl(from, SynPlaylist { items: a, ..Default::default() });
        self.pl(from + 1, SynPlaylist { items: b, ..Default::default() });
    }
}

/// Puts an entry mark every `every` seconds of playing time.
pub fn syn_chapters(items: &[SynItem], every: f64) -> Vec<Mark> {
    let mut marks = Vec::new();
    let (mut next, mut at) = (0.0f64, 0.0f64);
    for (i, it) in items.iter().enumerate() {
        let d = ticks45(it.out.wrapping_sub(it.in_));
        while next < at + d {
            marks.push(Mark {
                type_: 1,
                item: i,
                time: it.in_.wrapping_add(((next - at) * f64::from(SEC)) as u32),
                pid: 0xffff,
                duration: 0,
            });
            next += every;
        }
        at += d;
    }
    marks
}

/// Whether a playlist plays exactly these clips in this order.
pub fn same_clips(pl: Option<&Playlist>, names: &[String]) -> bool {
    match pl {
        Some(p) => p.items.len() == names.len() && p.items.iter().zip(names).all(|(i, n)| &i.clip == n),
        None => false,
    }
}

/// A film with decoys, small enough to write to a folder.
pub fn small_disc(seed: i64) -> (SynDisc, Vec<String>) {
    let mut s = new_syn(seed);
    let film = s.film(6, 600.0, Evidence { carry: true, ..Default::default() });
    s.feature(800, &film);
    s.decoys(&film, 12, 0, &["permute", "repeat"]);
    s.extras(900);
    s.objs = vec![
        MovieObject { commands: vec![jump_title(1)], ..Default::default() },
        MovieObject { commands: vec![play(800)], ..Default::default() },
    ];
    s.titles = vec![hdmv(1)];
    (s.shrink(), film)
}

/// An obfuscated disc of `n` playlists: one film of 30 reels and decoys of every kind.
pub fn big_disc(n: usize) -> (SynDisc, i32) {
    let mut s = new_syn(n as i64);
    let film = s.film(30, 220.0, Evidence { carry: true, layout: true, ..Default::default() });
    let feature = (n / 3) as i32;
    s.feature(feature, &film);
    s.decoys(&film, n - 1, 0, &["permute", "permute", "repeat", "subset", "dust", "permute"]);
    (s, feature)
}

// ---------------------------------------------------------------- the in-memory source

/// A disc held in memory. Stream files have a size and a place and no bytes.
#[derive(Debug, Default)]
pub struct MemSource {
    /// By upper-case path.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Upper-case path to the name as written.
    pub names: BTreeMap<String, String>,
    /// Stream files, by upper-case path.
    pub streams: BTreeMap<String, FileExtent>,
    /// How many files were read.
    pub reads: AtomicUsize,
}

impl MemSource {
    /// A copy of this source with one file replaced; `backup` also replaces the BACKUP copy.
    pub fn with_file(&self, name: &str, b: &[u8], backup_too: bool) -> MemSource {
        let mut m =
            MemSource { files: self.files.clone(), names: self.names.clone(), streams: self.streams.clone(), reads: AtomicUsize::new(0) };
        m.files.insert(name.to_uppercase(), b.to_vec());
        if backup_too {
            m.files.insert(name.replacen("BDMV/", "BDMV/BACKUP/", 1).to_uppercase(), b.to_vec());
        }
        m
    }
}

impl Source for MemSource {
    fn read_file(&self, name: &str, max: i64) -> Result<Vec<u8>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let b = self.files.get(&name.to_uppercase()).ok_or_else(|| Error::file(name, "not on this disc"))?;
        let n = usize::try_from(max).map_or(b.len(), |m| m.min(b.len()));
        Ok(b[..n].to_vec())
    }

    fn extents(&self, name: &str) -> Result<Vec<FileExtent>> {
        self.streams.get(&name.to_uppercase()).map(|e| vec![e.clone()]).ok_or_else(|| Error::file(name, "not on this disc"))
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        let prefix = format!("{}/", dir.trim_matches('/').to_uppercase());
        let mut out: Vec<String> = self
            .names
            .iter()
            .filter(|(up, _)| up.starts_with(&prefix) && !up[prefix.len()..].contains('/'))
            .map(|(_, n)| n[prefix.len()..].to_string())
            .collect();
        out.sort();
        Ok(out)
    }

    fn files(&self) -> Vec<String> {
        self.names.values().cloned().collect()
    }

    fn open(&self, name: &str) -> Result<Arc<dyn Image>> {
        Err(Error::file(name, "not on this disc"))
    }

    fn describe(&self) -> String {
        "a synthetic disc".into()
    }
}

// ---------------------------------------------------------------- a BD-J object, a JAR, a class

fn crc32(b: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &x in b {
        crc ^= u32::from(x);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A ZIP archive of stored (uncompressed) entries.
pub fn zip_store(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let le32 = |v: u32| v.to_le_bytes().to_vec();
    let le16 = |v: u16| v.to_le_bytes().to_vec();
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let off = out.len() as u32;
        let crc = crc32(data);
        let head = cat(&[
            &le16(20),
            &le16(0),
            &le16(0),
            &le16(0),
            &le16(0x21),
            &le32(crc),
            &le32(data.len() as u32),
            &le32(data.len() as u32),
            &le16(name.len() as u16),
            &le16(0),
        ]);
        out.extend(cat(&[&le32(0x0403_4b50), &head, name.as_bytes(), data]));
        central.extend(cat(&[&le32(0x0201_4b50), &le16(20), &head, &le16(0), &le16(0), &le16(0), &le32(0), &le32(off), name.as_bytes()]));
    }
    let start = out.len() as u32;
    let n = entries.len() as u16;
    out.extend(&central);
    out.extend(cat(&[&le32(0x0605_4b50), &le16(0), &le16(0), &le16(n), &le16(n), &le32(central.len() as u32), &le32(start), &le16(0)]));
    out
}

/// A ZIP64 archive of stored entries: every size and offset is given in the ZIP64 extra field
/// (the plain fields hold 0xFFFFFFFF), and the directory ends with the ZIP64 record and locator
/// (the plain end record's counts, size and offset are saturated too).
pub fn zip64_store(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let le64 = |v: u64| v.to_le_bytes().to_vec();
    let le32 = |v: u32| v.to_le_bytes().to_vec();
    let le16 = |v: u16| v.to_le_bytes().to_vec();
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let off = out.len() as u64;
        let crc = crc32(data);
        let local = cat(&[
            &le32(0x0403_4b50),
            &le16(45),
            &le16(0),
            &le16(0),
            &le16(0),
            &le16(0x21),
            &le32(crc),
            &le32(data.len() as u32),
            &le32(data.len() as u32),
            &le16(name.len() as u16),
            &le16(0),
            name.as_bytes(),
            data,
        ]);
        out.extend(local);
        // Id 1: uncompressed size, compressed size, header offset.
        let extra = cat(&[&le16(1), &le16(24), &le64(data.len() as u64), &le64(data.len() as u64), &le64(off)]);
        central.extend(cat(&[
            &le32(0x0201_4b50),
            &le16(45),
            &le16(45),
            &le16(0),
            &le16(0),
            &le16(0),
            &le16(0x21),
            &le32(crc),
            &le32(0xffff_ffff),
            &le32(0xffff_ffff),
            &le16(name.len() as u16),
            &le16(extra.len() as u16),
            &le16(0),
            &le16(0),
            &le16(0),
            &le32(0),
            &le32(0xffff_ffff),
            name.as_bytes(),
            &extra,
        ]));
    }
    let start = out.len() as u64;
    let n = entries.len() as u64;
    out.extend(&central);
    let record = out.len() as u64;
    out.extend(cat(&[
        &le32(0x0606_4b50),
        &le64(44),
        &le16(45),
        &le16(45),
        &le32(0),
        &le32(0),
        &le64(n),
        &le64(n),
        &le64(central.len() as u64),
        &le64(start),
    ]));
    out.extend(cat(&[&le32(0x0706_4b50), &le32(0), &le64(record), &le32(1)]));
    out.extend(cat(&[
        &le32(0x0605_4b50),
        &le16(0xffff),
        &le16(0xffff),
        &le16(0xffff),
        &le16(0xffff),
        &le32(0xffff_ffff),
        &le32(0xffff_ffff),
        &le16(0),
    ]));
    out
}

/// Like [`syn_jar`], as a ZIP64 archive.
pub fn syn_jar64(strs: &[&str], nums: &[i32]) -> Vec<u8> {
    let class = syn_class(strs, nums);
    zip64_store(&[("com/example/Menu.class", &class), ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n")])
}

/// Builds a JAR file holding one class whose constants are the given strings and whose one
/// method pushes the given numbers. (Its entries are stored, not compressed.)
pub fn syn_jar(strs: &[&str], nums: &[i32]) -> Vec<u8> {
    let class = syn_class(strs, nums);
    zip_store(&[("com/example/Menu.class", &class), ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\n")])
}

/// Writes a class file: constant pool, no fields, one method with a Code attribute.
pub fn syn_class(strs: &[&str], nums: &[i32]) -> Vec<u8> {
    struct Pool {
        cp: Vec<u8>,
        n: usize,
    }
    impl Pool {
        fn utf(&mut self, s: &str) -> usize {
            self.cp.push(1);
            self.cp.extend(be16(s.len()));
            self.cp.extend(s.as_bytes());
            self.n += 1;
            self.n - 1
        }
    }
    let mut p = Pool { cp: Vec::new(), n: 1 };
    let code = p.utf("Code");
    let name = p.utf("run");
    let desc = p.utf("()V");
    let this = p.utf("Menu");
    p.cp.push(7);
    p.cp.extend(be16(this));
    let this_class = p.n;
    p.n += 1;
    let mut body: Vec<u8> = Vec::new();
    for s in strs {
        let u = p.utf(s);
        p.cp.push(8);
        p.cp.extend(be16(u));
        body.extend([0x13, (p.n >> 8) as u8, p.n as u8, 0x57]); // ldc_w, pop
        p.n += 1;
    }
    for &v in nums {
        if (-128..=127).contains(&v) {
            body.extend([0x10, v as u8, 0x57]);
        } else if (-32768..=32767).contains(&v) {
            body.extend([0x11, (v >> 8) as u8, v as u8, 0x57]);
        } else {
            p.cp.push(3);
            p.cp.extend(be32(v as u32));
            body.extend([0x13, (p.n >> 8) as u8, p.n as u8, 0x57]);
            p.n += 1;
        }
    }
    body.push(0xb1); // return
    let attr = cat(&[&be16(2), &be16(1), &be32(body.len() as u32), &body, &be16(0), &be16(0)]);
    let method = cat(&[&be16(1), &be16(name), &be16(desc), &be16(1), &be16(code), &be32(attr.len() as u32), &attr]);
    cat(&[
        &be32(0xcafe_babe),
        &be16(0),
        &be16(47),
        &be16(p.n),
        &p.cp,
        &be16(0x21),
        &be16(this_class),
        &be16(0),
        &be16(0), // access, this, super, interfaces
        &be16(0), // fields
        &be16(1),
        &method,  // methods
        &be16(0), // attributes
    ])
}

/// Builds a BD-J object with one application in the named JAR and the given accessible playlists.
pub fn syn_bdjo(jar: &str, playlists: &[i32]) -> Vec<u8> {
    let mut b = vec![0u8; 48];
    copy_at(&mut b, 0, b"BDJO0200");
    let term = cat(&[&be32(0), b"*****", &[0x10], &[0u8; 4]]);
    let cache = cat(&[&be32(0), &[1, 0], &[1], jar.as_bytes(), b"*.*", &[0u8; 3]]);
    let mut access = cat(&[&be32(0), &be32((playlists.len() as u32) << 21)]);
    for p in playlists {
        access.extend(format!("{p:05}").as_bytes());
        access.push(0);
    }
    let text = |s: &str| -> Vec<u8> {
        let mut out = vec![s.len() as u8];
        out.extend(s.as_bytes());
        if s.len().is_multiple_of(2) {
            out.push(0);
        }
        out
    };
    let app = cat(&[
        &[1, 0x10],
        &be32(0x7fff_0001),
        &be16(0x4000),
        &[0u8; 10],
        &be16(0),
        &[1, 0xc0],
        &be16(0),
        &text(""),
        &be16(0),
        &text(jar),
        &text(""),
        &text("com.example.Menu"),
        &[0, 0],
    ]);
    let apps = cat(&[&be32(0), &[1, 0], &app]);
    cat(&[&b, &term, &cache, &access, &apps, &be32(0), &be16(0)])
}

// ---------------------------------------------------------------- a menu stream

/// One source packet: the time stamp, then a transport packet of `pid` carrying `payload`.
pub fn ts_packet(pid: u16, first: bool, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; 4];
    p.extend([0x47, (u8::from(first) << 6) | (pid >> 8) as u8, pid as u8, 0x10]);
    p.extend(payload);
    p.resize(192, 0);
    p
}

/// A segment of a graphics stream.
fn seg(typ: u8, data: &[u8]) -> Vec<u8> {
    cat(&[&[typ], &be16(data.len()), data])
}

/// A menu stream (IG, PID `pid`) as source packets: one page of 1920x1080 with two buttons, each drawn as a tiny
/// picture. Button 1 plays playlist `target`; button 2 has no commands. Write it over a clip's stream file.
pub fn ig_menu_stream(pid: u16, target: u32) -> Vec<u8> {
    let pds = seg(0x14, &[0, 0, 1, 235, 128, 128, 255]);
    let pic = |id: u16| seg(0x15, &cat(&[&be16(usize::from(id)), &[0, 0xc0], &[0, 0, 12], &be16(2), &be16(2), &[1, 1, 0, 0, 1, 1, 0, 0]]));
    let button = |id: u16, left: u16, right: u16, cmds: &[Command]| {
        let mut b = cat(&[&be16(usize::from(id)), &be16(0), &[0], &be16(100 * usize::from(id)), &be16(50)]);
        b.extend(cat(&[&be16(0xffff), &be16(0xffff), &be16(usize::from(left)), &be16(usize::from(right))]));
        b.extend(cat(&[&be16(1), &be16(1), &[0], &[0], &be16(2), &be16(2), &[0], &[0], &be16(0xffff), &be16(0xffff), &be16(cmds.len())]));
        for c in cmds {
            b.extend(cat(&[&be32(c.op), &be32(c.dst), &be32(c.src)]));
        }
        b
    };
    let group = |id: u16, left: u16, right: u16, cmds: &[Command]| {
        let mut g = cat(&[&be16(usize::from(id)), &[1]]);
        g.extend(button(id, left, right, cmds));
        g
    };
    let mut page = vec![0u8, 0];
    page.extend([0u8; 8]); // the user operations the page forbids
    page.extend([0, 0, 0, 0]); // no effects in, none out
    page.push(0); // animation rate
    page.extend(cat(&[&be16(1), &be16(0xffff), &[0], &[2]]));
    page.extend(group(1, 2, 2, &[play(target)]));
    page.extend(group(2, 1, 1, &[]));
    let mut ic = vec![0, 0, 0, 0x00]; // the length, then the flags: in a clip, not a pop-up
    ic.extend([0u8; 10]); // the timeouts
    ic.extend([0, 0, 0]);
    ic.push(1);
    ic.extend(page);
    let mut ics = cat(&[&be16(1920), &be16(1080), &[0x10, 0, 0, 0x80, 0xc0]]);
    ics.extend(ic);
    let segs = cat(&[&pds, &pic(1), &pic(2), &seg(0x18, &ics), &seg(0x80, &[])]);
    let mut pes = vec![0, 0, 1, 0xbd];
    pes.extend(be16(segs.len() + 3));
    pes.extend([0x80, 0, 0]);
    pes.extend(segs);
    while !pes.len().is_multiple_of(184) {
        pes.push(0);
    }
    let mut out = Vec::new();
    for (i, c) in pes.chunks(184).enumerate() {
        out.extend(ts_packet(pid, i == 0, c));
    }
    out
}

// ---------------------------------------------------------------- a BD-J disc

/// Builds a BD-J object with one application.
/// A BD-J object of one application that starts by itself and is bound to no title.
pub fn bdjo(class: &str, params: &[&str]) -> Vec<u8> {
    bdjo_apps(&[BdjApp { id: 0x4001, bound: false, class, params }])
}

/// One application of a made-up BD-J object; it starts by itself.
pub struct BdjApp<'a> {
    pub id: u16,
    /// Whether it ends with its title.
    pub bound: bool,
    pub class: &'a str,
    pub params: &'a [&'a str],
}

pub fn bdjo_apps(apps: &[BdjApp<'_>]) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::new();
    fn u32_(b: &mut Vec<u8>, v: u32) {
        b.extend(v.to_be_bytes());
    }
    fn u16_(b: &mut Vec<u8>, v: u16) {
        b.extend(v.to_be_bytes());
    }
    fn str_(b: &mut Vec<u8>, s: &str) {
        b.push(s.len() as u8);
        b.extend(s.as_bytes());
        if (s.len() + 1) & 1 != 0 {
            b.push(0);
        }
    }
    b.extend(b"BDJO0200");
    b.extend([0u8; 40]);
    u32_(&mut b, 10);
    b.extend(b"*****");
    b.extend([0u8; 5]);
    u32_(&mut b, 2);
    b.extend([0, 0]);
    u32_(&mut b, 4);
    u32_(&mut b, 0);
    u32_(&mut b, 0);
    b.extend([apps.len() as u8, 0]);
    for a in apps {
        b.extend([1, 0x10]);
        u32_(&mut b, 0x1234_5678);
        u16_(&mut b, a.id);
        b.extend([0u8; 10]);
        u16_(&mut b, 0);
        b.extend([200, if a.bound { 0xf0 } else { 0x70 }]);
        u16_(&mut b, 0);
        str_(&mut b, "");
        u16_(&mut b, 0);
        str_(&mut b, "00000");
        str_(&mut b, "");
        str_(&mut b, a.class);
        // The parameters: the block's length, then each one's length byte and text; the block is padded to even.
        let mut block = Vec::new();
        for p in a.params {
            block.push(p.len() as u8);
            block.extend(p.as_bytes());
        }
        b.push(block.len() as u8);
        b.extend(&block);
        if (block.len() + 1) & 1 != 0 {
            b.push(0);
        }
    }
    u32_(&mut b, 0);
    u16_(&mut b, 0);
    b
}

/// The files of a disc whose first play and top menu are one BD-J object, with its JAR (`00000`), one
/// empty playlist and clip, and a sound file: what the Java tests and the command line's `bdj` run on.
pub fn bdj_disc_files(jar: Vec<u8>, object: Vec<u8>) -> BTreeMap<String, Vec<u8>> {
    let mut index = vec![0u8; 78];
    index[..8].copy_from_slice(b"INDX0200");
    index[8..12].copy_from_slice(&78u32.to_be_bytes());
    let mut entry = vec![0u8; 12];
    entry[0] = 2 << 6;
    entry[4] = 3 << 6;
    entry[6..11].copy_from_slice(b"00000");
    index.extend([0, 0, 0, 0]);
    index.extend(&entry);
    index.extend(&entry);
    index.extend([0, 0]);
    let mut mpls = vec![0u8; 90];
    mpls[..8].copy_from_slice(b"MPLS0200");
    mpls[8..12].copy_from_slice(&58u32.to_be_bytes());
    mpls[12..16].copy_from_slice(&70u32.to_be_bytes());
    let mut clpi = vec![0u8; 90];
    clpi[..8].copy_from_slice(b"HDMV0200");
    clpi[8..12].copy_from_slice(&60u32.to_be_bytes());
    clpi[12..16].copy_from_slice(&70u32.to_be_bytes());
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    files.insert("BDMV/index.bdmv".into(), index);
    files.insert("BDMV/MovieObject.bdmv".into(), [b"MOBJ0200".as_slice(), &[0u8; 42]].concat());
    files.insert("BDMV/PLAYLIST/00001.mpls".into(), mpls);
    files.insert("BDMV/CLIPINF/00001.clpi".into(), clpi);
    files.insert("BDMV/STREAM/00001.m2ts".into(), vec![0u8; 192]);
    files.insert("BDMV/BDJO/00000.bdjo".into(), object);
    files.insert("BDMV/JAR/00000.jar".into(), jar);
    files.insert("BDMV/AUXDATA/sound.bdmv".into(), b"BCLK".to_vec());
    files
}

// ---------------------------------------------------------------- a subtitle stream

/// One display set of a subtitle (PG) stream: at `pts` (45 kHz, the clip's time) it shows a 4x2
/// picture at (100, 900), marked forced or not, or with `show` false clears what was shown.
#[derive(Debug, Clone, Copy, Default)]
pub struct PgSet {
    /// When it takes effect, 45 kHz on the clip's clock.
    pub pts: u32,
    /// A picture shows; else what showed is cleared.
    pub show: bool,
    /// The picture is forced (shown even with subtitles off).
    pub forced: bool,
}

/// The five bytes of a PES time stamp (90 kHz).
fn pes_pts(p90: u64) -> [u8; 5] {
    [
        0x21 | (((p90 >> 30) & 7) << 1) as u8,
        (p90 >> 22) as u8,
        ((((p90 >> 15) & 0x7f) << 1) | 1) as u8,
        (p90 >> 7) as u8,
        (((p90 & 0x7f) << 1) | 1) as u8,
    ]
}

/// A subtitle stream (PG, PID `pid`) as source packets, one PES with its time stamp for each display
/// set: composition, window, palette, the picture when one shows, and the end. Write it over a
/// clip's stream file.
pub fn pg_stream(pid: u16, sets: &[PgSet]) -> Vec<u8> {
    let mut out = Vec::new();
    for (n, set) in sets.iter().enumerate() {
        let mut pcs = cat(&[&be16(1920), &be16(1080), &[0x10], &be16(n), &[if n == 0 { 0x80 } else { 0 }, 0, 0]]);
        if set.show {
            pcs.push(1);
            pcs.extend(cat(&[&be16(1), &[0, if set.forced { 0x40 } else { 0 }], &be16(100), &be16(900)]));
        } else {
            pcs.push(0);
        }
        let mut segs = cat(&[&seg(0x16, &pcs), &seg(0x17, &cat(&[&[1, 0], &be16(100), &be16(900), &be16(4), &be16(2)]))]);
        if set.show {
            let rle = [1u8, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0];
            segs.extend(seg(0x14, &[0, 0, 1, 235, 128, 128, 255]));
            segs.extend(seg(0x15, &cat(&[&be16(1), &[0, 0xc0], &[0, 0, (4 + rle.len()) as u8], &be16(4), &be16(2), &rle])));
        }
        segs.extend(seg(0x80, &[]));
        let mut pes = cat(&[&[0, 0, 1, 0xbd], &be16(segs.len() + 8), &[0x80, 0x80, 5], &pes_pts(u64::from(set.pts) * 2)]);
        pes.extend(segs);
        for (i, c) in pes.chunks(184).enumerate() {
            out.extend(ts_packet(pid, i == 0, c));
        }
    }
    out
}

// ---------------------------------------------------------------- fixtures written to folders

/// One play item of an `Fx` fixture.
#[derive(Debug, Clone, Default)]
pub struct FxItem {
    pub clip: String,
    pub in_: u32,
    pub out: u32,
    pub stc: u8,
    /// Languages.
    pub audio: Vec<String>,
    pub pg: Vec<String>,
    /// Extra angle clips.
    pub angles: Vec<String>,
}

/// A playlist of an `Fx` fixture.
#[derive(Debug, Clone, Default)]
pub struct FxPlaylist {
    pub items: Vec<FxItem>,
    pub marks: Vec<Mark>,
    /// A 3D dependent-view sub-path.
    pub ss: bool,
}

fn fx_stream_entry(pid: u16) -> Vec<u8> {
    vec![9, 1, (pid >> 8) as u8, pid as u8, 0, 0, 0, 0, 0, 0]
}

/// Writes an .mpls for a fixture playlist.
pub fn fx_mpls(p: &FxPlaylist) -> Vec<u8> {
    let mut head = vec![0u8; 58];
    copy_at(&mut head, 0, b"MPLS0200");
    head[45] = 1;
    put32(&mut head, 8, 58);
    let n_sub = usize::from(p.ss);
    let mut list = cat(&[&[0u8; 6], &be16(p.items.len()), &be16(n_sub)]);
    for it in &p.items {
        let mut flags = 1;
        if !it.angles.is_empty() {
            flags |= 0x10;
        }
        let mut pi = cat(&[
            format!("{}M2TS", it.clip).as_bytes(),
            &be16(flags),
            &[it.stc],
            &be32(it.in_),
            &be32(it.out),
            &[0u8; 8],
            &[0, 0],
            &be16(0),
        ]);
        if !it.angles.is_empty() {
            pi.extend([(it.angles.len() + 1) as u8, 0]);
            for a in &it.angles {
                pi.extend(cat(&[format!("{a}M2TS").as_bytes(), &[0]]));
            }
        }
        let mut stn = vec![0u8; 16];
        stn[4] = 1;
        stn[5] = it.audio.len() as u8;
        stn[6] = it.pg.len() as u8;
        stn.extend(fx_stream_entry(0x1011));
        stn.extend([5, 0x1b, 0x61, 0, 0, 0]);
        for (k, l) in it.audio.iter().enumerate() {
            let l = l.as_bytes();
            stn.extend(fx_stream_entry(0x1100 + k as u16));
            stn.extend([5, 0x81, 0x31, l[0], l[1], l[2]]);
        }
        for (k, l) in it.pg.iter().enumerate() {
            let l = l.as_bytes();
            stn.extend(fx_stream_entry(0x1200 + k as u16));
            stn.extend([5, 0x90, l[0], l[1], l[2], 0]);
        }
        let l = stn.len() - 2;
        put16(&mut stn, 0, l as u16);
        pi.extend(stn);
        list.extend(be16(pi.len()));
        list.extend(pi);
    }
    if p.ss {
        list.extend(cat(&[&be32(6), &[0, 8, 0, 0, 0, 0]]));
    }
    let mark_start = 58 + list.len();
    put32(&mut head, 12, mark_start as u32);
    let mut out = cat(&[&head, &list, &[0u8; 4], &be16(p.marks.len())]);
    for m in &p.marks {
        let mut e = vec![0u8; 14];
        e[1] = m.type_ as u8;
        put16(&mut e, 2, m.item as u16);
        put32(&mut e, 4, m.time);
        put16(&mut e, 8, 0xffff);
        out.extend(e);
    }
    out
}

/// Writes clip information with one time base [start, end) and an entry point every `every`
/// seconds, spread over the clip's packets.
pub fn fx_clip(packets: u32, start: u32, end: u32, every: i32) -> Vec<u8> {
    let mut b = build_clip(packets, &[STCSequence { pcr_pid: 0x1001, start, end, ..Default::default() }]);
    if every <= 0 {
        return b;
    }
    let mut pts: Vec<u32> = Vec::new();
    let mut t = start;
    while t < end {
        pts.push(t);
        t += every as u32 * SEC;
    }
    let cpi = b.len();
    put32(&mut b, 16, cpi as u32);
    let n = pts.len() as u64;
    let v = n << 18 | n;
    let mut body = cat(&[&[0, 1], &be16(0x1011), &be16((v >> 32) as usize), &be32(v as u32), &be32(14)]);
    body.extend(be32((4 + 8 * pts.len()) as u32));
    let mut fine = Vec::new();
    for (k, &t) in pts.iter().enumerate() {
        let p90 = u64::from(t) * 2;
        let spn = (t - start) / SEC; // one packet per second: enough to tell entry points apart
        body.extend(cat(&[&be32((k as u32) << 14 | ((p90 >> 19) as u32 & 0x3fff)), &be32(spn)]));
        fine.extend(be32((((p90 >> 9) & 0x7ff) as u32) << 17 | (spn & 0x1ffff)));
    }
    body.extend(fine);
    cat(&[&b, &be32((body.len() + 2) as u32), &be16(1), &body])
}

/// A disc being put together from files, written to a folder when opened.
#[derive(Debug, Clone, Default)]
pub struct FxDisc {
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Starts a fixture disc with an index and movie objects.
pub fn new_fx(first: &IndexObject, top: &IndexObject, titles: &[IndexObject], objs: &[MovieObject]) -> FxDisc {
    let mut files = BTreeMap::new();
    files.insert("BDMV/index.bdmv".to_string(), build_index("0200", first, top, titles));
    files.insert("BDMV/MovieObject.bdmv".to_string(), build_mobj(objs));
    FxDisc { files }
}

impl FxDisc {
    /// Adds a clip of the given length in minutes.
    pub fn clip(&mut self, name: &str, minutes: f64, every: i32) -> &mut Self {
        self.clip_at(name, SEC, (f64::from(SEC) + minutes * 60.0 * f64::from(SEC)) as u32, every)
    }

    /// Adds a clip with the given time base.
    pub fn clip_at(&mut self, name: &str, start: u32, end: u32, every: i32) -> &mut Self {
        self.files.insert(format!("BDMV/CLIPINF/{name}.clpi"), fx_clip(32, start, end, every));
        self.files.insert(format!("BDMV/STREAM/{name}.m2ts"), stream(32));
        self
    }

    /// Replaces a clip's stream file, such as with a subtitle stream.
    pub fn stream_bytes(&mut self, name: &str, b: Vec<u8>) -> &mut Self {
        self.files.insert(format!("BDMV/STREAM/{name}.m2ts"), b);
        self
    }

    /// Adds playlist `n`.
    pub fn pl(&mut self, n: i32, p: &FxPlaylist) -> &mut Self {
        self.files.insert(format!("BDMV/PLAYLIST/{n:05}.mpls"), fx_mpls(p));
        self
    }

    /// Writes the disc to a folder and opens it.
    pub fn open(&self) -> TempDisc {
        let dir = write_disc(&self.files);
        let disc = open(dir.path()).expect("the fixture opens");
        TempDisc { disc, dir }
    }
}

/// Plays a whole clip made by `FxDisc::clip(name, minutes)`.
pub fn whole(name: &str, minutes: f64, langs: &[&str]) -> FxItem {
    let langs: Vec<String> = if langs.is_empty() { vec!["eng".into()] } else { langs.iter().map(|s| s.to_string()).collect() };
    FxItem {
        clip: name.into(),
        in_: SEC,
        out: (f64::from(SEC) + minutes * 60.0 * f64::from(SEC)) as u32,
        audio: langs,
        pg: vec!["eng".into()],
        ..Default::default()
    }
}

/// Puts a chapter mark every `minutes` into a one-item playlist of the given length.
pub fn chapters_every(total: f64, minutes: f64, item: usize, in_: u32) -> Vec<Mark> {
    let mut m = Vec::new();
    let mut t = 0.0;
    while t < total {
        m.push(Mark { type_: 1, item, time: in_.wrapping_add((t * 60.0 * f64::from(SEC)) as u32), ..Default::default() });
        t += minutes;
    }
    m
}

/// An HDMV title entry.
pub fn hdmv_title(obj: usize) -> IndexObject {
    hdmv(obj)
}

fn mo(cmds: Vec<Command>) -> MovieObject {
    MovieObject { commands: cmds, ..Default::default() }
}

/// A plain film: three reels in order with even chapters, a trailer, its 3D twin and a
/// multi-angle extra.
pub fn fx_simple_movie() -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[hdmv_title(1)], &[mo(vec![play(1)]), mo(vec![play(1)])]);
    f.clip("00001", 40.0, 5)
        .clip("00002", 40.0, 5)
        .clip("00003", 40.0, 5)
        .clip("00009", 2.0, 0)
        .clip("00020", 10.0, 0)
        .clip("00021", 10.0, 0);
    let film = vec![whole("00001", 40.0, &["eng", "fra"]), whole("00002", 40.0, &["eng", "fra"]), whole("00003", 40.0, &["eng", "fra"])];
    let mut marks = Vec::new();
    for i in 0..film.len() {
        marks.extend(chapters_every(40.0, 8.0, i, SEC));
    }
    f.pl(1, &FxPlaylist { items: film.clone(), marks: marks.clone(), ss: false });
    f.pl(2, &FxPlaylist { items: vec![whole("00009", 2.0, &[])], ..Default::default() });
    f.pl(3, &FxPlaylist { items: film, marks, ss: true });
    let mut angled = whole("00020", 10.0, &[]);
    angled.angles = vec!["00021".into()];
    f.pl(4, &FxPlaylist { items: vec![angled], ..Default::default() });
    f
}

/// Obfuscation with `n` playlists of the same 20 reels; only one (`real`) plays them in order.
/// The rest are permutations.
pub fn fx_obfuscated(n: i32, real: i32) -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    let mut reels = Vec::new();
    for i in 0..20 {
        let name = format!("{:05}", 100 + i);
        f.clip(&name, 6.0, 0);
        reels.push(whole(&name, 6.0, &["eng", "spa"]));
    }
    let mut rnd = Rnd::new(7);
    for p in 0..n {
        let mut items = reels.clone();
        if p != real {
            loop {
                rnd.shuffle(&mut items);
                if items[0].clip != reels[0].clip || items[1].clip != reels[1].clip {
                    break;
                }
            }
        }
        f.pl(p, &FxPlaylist { items, ..Default::default() });
    }
    f
}

/// A shuffled decoy longer than the real film: it plays the real film's segments out of order
/// plus an extra reel. The real one's cuts meet through the clip's packet map rather than
/// exactly in time.
pub fn fx_shuffled_longer() -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    f.clip("00001", 100.0, 10).clip("00002", 30.0, 0);
    let mut real = Vec::new();
    for k in 0..10u32 {
        let mut in_ = SEC + k * 10 * 60 * SEC;
        let out = in_ + 10 * 60 * SEC;
        if k > 0 {
            in_ += 3 * SEC; // starts at the same entry point as the last one ended, 3 s on
        }
        real.push(FxItem {
            clip: "00001".into(),
            in_,
            out,
            audio: vec!["eng".into(), "fra".into(), "deu".into()],
            pg: vec!["eng".into(), "fra".into()],
            ..Default::default()
        });
    }
    let mut decoy: Vec<FxItem> = [7, 2, 9, 0, 5, 3, 8, 1, 6, 4].iter().map(|&i| real[i].clone()).collect();
    decoy.push(whole("00002", 30.0, &[]));
    for d in &mut decoy {
        d.audio = vec!["eng".into()];
        d.pg = Vec::new();
    }
    f.pl(10, &FxPlaylist { items: decoy, ..Default::default() });
    f.pl(11, &FxPlaylist { items: real, marks: chapters_every(100.0, 10.0, 0, SEC), ss: false });
    f
}

/// Clips that are missing or empty, and a playlist running past its clip.
pub fn fx_missing_clips() -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    f.clip("00001", 90.0, 0).clip("00002", 150.0, 0).clip("00003", 150.0, 0).clip("00004", 30.0, 0);
    f.files.remove("BDMV/STREAM/00002.m2ts"); // its stream file is gone
    f.files.insert("BDMV/STREAM/00003.m2ts".into(), Vec::new()); // its stream file is empty
    f.pl(1, &FxPlaylist { items: vec![whole("00002", 150.0, &[])], ..Default::default() });
    f.pl(2, &FxPlaylist { items: vec![whole("00003", 150.0, &[])], ..Default::default() });
    f.pl(
        3,
        &FxPlaylist {
            items: vec![FxItem { clip: "00004".into(), in_: SEC, out: 200 * 60 * SEC, audio: vec!["eng".into()], ..Default::default() }],
            ..Default::default()
        },
    ); // past the clip's end
    f.pl(4, &FxPlaylist { items: vec![whole("00077", 160.0, &[])], ..Default::default() }); // no such clip
    f.pl(5, &FxPlaylist { items: vec![whole("00001", 90.0, &[])], ..Default::default() });
    f
}

/// HDMV first play shows a logo, then jumps to title 1, whose program puts 800 in a register and
/// plays that playlist. 00799 is a little longer.
pub fn fx_first_play_800() -> FxDisc {
    let first = mo(vec![play(5), jump_title(1)]);
    let title1 = mo(vec![move_(10, 800), Command { op: 0x2200_0000, dst: 10, src: 0 }]);
    let menu = mo(vec![Command { op: 0x2200_0000, dst: 4000, src: 0 }]); // a register nobody set
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(2), &[hdmv_title(1)], &[first, title1, menu]);
    f.clip("00005", 0.25, 0).clip("00800", 100.0, 0).clip("00799", 100.5, 0);
    f.pl(5, &FxPlaylist { items: vec![whole("00005", 0.25, &[])], ..Default::default() });
    f.pl(799, &FxPlaylist { items: vec![whole("00799", 100.5, &[])], ..Default::default() });
    f.pl(800, &FxPlaylist { items: vec![whole("00800", 100.0, &[])], ..Default::default() });
    f
}

/// A BD-J disc: nothing to read statically, so the structure decides.
pub fn fx_bdj() -> FxDisc {
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    let mut f = new_fx(&j, &j, std::slice::from_ref(&j), &[]);
    f.clip("00001", 1.0, 0).clip("00002", 60.0, 0).clip("00003", 60.0, 0).clip("00004", 2.0, 0);
    f.pl(1, &FxPlaylist { items: vec![whole("00001", 1.0, &[])], ..Default::default() });
    f.pl(2, &FxPlaylist { items: vec![whole("00003", 60.0, &[]), whole("00002", 60.0, &[])], ..Default::default() }); // the reels backwards
    f.pl(3, &FxPlaylist { items: vec![whole("00002", 60.0, &[]), whole("00003", 60.0, &[])], ..Default::default() });
    f.pl(4, &FxPlaylist { items: vec![whole("00004", 2.0, &[])], ..Default::default() });
    f
}

/// A TV disc: four 22-minute episodes in playlists numbered out of order and a play-all playlist.
pub fn fx_tv() -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    let lens = [22.0, 23.0, 21.5, 22.5];
    let mut all = Vec::new();
    for (i, &l) in lens.iter().enumerate() {
        let name = format!("{:05}", i + 1);
        f.clip(&name, l, 0);
        all.push(whole(&name, l, &[]));
    }
    f.pl(10, &FxPlaylist { items: vec![all[2].clone()], marks: chapters_every(21.5, 5.0, 0, SEC), ss: false });
    f.pl(11, &FxPlaylist { items: vec![all[0].clone()], marks: chapters_every(22.0, 5.0, 0, SEC), ss: false });
    f.pl(12, &FxPlaylist { items: vec![all[3].clone()], marks: chapters_every(22.5, 5.0, 0, SEC), ss: false });
    f.pl(13, &FxPlaylist { items: vec![all[1].clone()], marks: chapters_every(23.0, 5.0, 0, SEC), ss: false });
    f.pl(20, &FxPlaylist { items: all, ..Default::default() });
    f.clip("00030", 3.0, 0);
    f.pl(30, &FxPlaylist { items: vec![whole("00030", 3.0, &[])], ..Default::default() });
    f
}

/// A TV disc whose first episode is as long as two, with others of the usual length, a copy of the first and two
/// extras of a length. With no `second_begins` the long one has no chapter where a second episode would begin.
pub fn fx_tv_double(second_begins: bool) -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    for (name, l) in [("00001", 88.7), ("00002", 44.0), ("00003", 43.9), ("00010", 23.0), ("00011", 22.4)] {
        f.clip(name, l, 0);
    }
    let marks =
        |at: &[f64]| at.iter().map(|m| Mark { type_: 1, time: SEC + (m * 60.0) as u32 * SEC, ..Default::default() }).collect::<Vec<_>>();
    let long = marks(if second_begins { &[0.0, 17.8, 44.0, 64.3] } else { &[0.0, 17.8, 35.0, 64.3] });
    f.pl(800, &FxPlaylist { items: vec![whole("00001", 88.7, &[])], marks: long.clone(), ss: false });
    f.pl(801, &FxPlaylist { items: vec![whole("00001", 88.7, &[])], marks: long, ss: false });
    f.pl(802, &FxPlaylist { items: vec![whole("00002", 44.0, &[])], marks: chapters_every(44.0, 9.0, 0, SEC), ss: false });
    f.pl(804, &FxPlaylist { items: vec![whole("00003", 43.9, &[])], marks: chapters_every(43.9, 9.0, 0, SEC), ss: false });
    f.pl(261, &FxPlaylist { items: vec![whole("00010", 23.0, &[])], ..Default::default() });
    f.pl(262, &FxPlaylist { items: vec![whole("00011", 22.4, &[])], ..Default::default() });
    f
}

/// Segment spam: a decoy of 600 nine-second items (90 minutes) beside an 80-minute film, and one
/// of 400 half-second items.
pub fn fx_segment_spam() -> FxDisc {
    let mut f = new_fx(&hdmv_title(0), &hdmv_title(0), &[], &[MovieObject::default()]);
    f.clip("00001", 40.0, 0).clip("00002", 40.0, 0).clip("00003", 95.0, 0);
    f.pl(1, &FxPlaylist { items: vec![whole("00001", 40.0, &[]), whole("00002", 40.0, &[])], ..Default::default() });
    let (mut spam, mut dust) = (Vec::new(), Vec::new());
    for k in 0..600u32 {
        let in_ = SEC + k * 9 * SEC;
        spam.push(FxItem { clip: "00003".into(), in_, out: in_ + 9 * SEC, audio: vec!["eng".into()], ..Default::default() });
    }
    for k in 0..400u32 {
        let in_ = SEC + k * SEC;
        dust.push(FxItem { clip: "00003".into(), in_, out: in_ + SEC / 2, audio: vec!["eng".into()], ..Default::default() });
    }
    f.pl(2, &FxPlaylist { items: spam, ..Default::default() });
    f.pl(3, &FxPlaylist { items: dust, ..Default::default() });
    f
}

// ---------------------------------------------------------------- UDF images

const UDF_SECTOR: i64 = 2048;

/// What a UDF image is written with.
#[derive(Debug, Clone, Default)]
pub struct UdfOptions {
    /// Damages the metadata file's entry, so the reader must turn to the mirror.
    pub break_metadata_file: bool,
    /// Files (upper-case paths) whose bytes are kept inside their file entry, as UDF allows for
    /// small files.
    pub embed: Vec<String>,
    /// Gives each file entry room for only this many allocation descriptors before it continues
    /// in another block (0 = no limit).
    pub chain_ads: usize,
}

/// A file to put in a UDF image.
#[derive(Debug, Clone, Default)]
pub struct UdfFile {
    pub path: String,
    /// `None` for a hole of `size` bytes.
    pub data: Option<Vec<u8>>,
    pub size: i64,
    /// For a hole: bytes written at its start, to tell it by.
    pub head: Vec<u8>,
}

struct UdfWriter {
    f: std::fs::File,
    part: i64,
    meta: Vec<Vec<u8>>,
    next: i64,
    opt: UdfOptions,
    extents: BTreeMap<String, Vec<i64>>,
}

fn udf_tag(b: &mut [u8], id: u16, loc: u32) {
    b[0..2].copy_from_slice(&id.to_le_bytes());
    b[2..4].copy_from_slice(&3u16.to_le_bytes());
    b[12..16].copy_from_slice(&loc.to_le_bytes());
    if id == 266 {
        // An (extended) file entry's ICB tag: strategy type 4, the only one UDF records (UDF 2.3.5.1).
        b[20..22].copy_from_slice(&4u16.to_le_bytes());
    }
}

/// Writes a domain entity identifier (ECMA-167 1/7.4, UDF 2.1.5.2): flags, `*OSTA UDF Compliant`, and
/// the UDF revision (2.50) the volume needs.
fn udf_domain_id(b: &mut [u8], at: usize) {
    copy_max(b, at + 1, b"*OSTA UDF Compliant");
    b[at + 24..at + 26].copy_from_slice(&0x0250u16.to_le_bytes());
}

/// CRC-ITU-T (CRC-16/XMODEM: polynomial 0x1021, from zero, no final inversion) as ECMA-167 3/7.2.6
/// asks for a descriptor's body.
pub fn udf_crc(b: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &x in b {
        crc ^= u16::from(x) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// Gives a descriptor its tag's CRC length, CRC and checksum (ECMA-167 3/7.2): `len` is the
/// descriptor's whole length, tag included. Call it when everything after the tag is final.
fn udf_seal(b: &mut [u8], len: usize) {
    let len = len.min(b.len());
    let crc = udf_crc(&b[16..len]);
    b[8..10].copy_from_slice(&crc.to_le_bytes());
    b[10..12].copy_from_slice(&((len - 16) as u16).to_le_bytes());
    b[4] = b[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |a, (_, x)| a.wrapping_add(*x));
}

fn udf_long_ad(length: u32, block: u32, part: u16) -> Vec<u8> {
    let mut b = vec![0u8; 16];
    b[0..4].copy_from_slice(&length.to_le_bytes());
    b[4..8].copy_from_slice(&block.to_le_bytes());
    b[8..10].copy_from_slice(&part.to_le_bytes());
    b
}

fn le32_at(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn copy_max(b: &mut [u8], at: usize, s: &[u8]) {
    let n = s.len().min(b.len().saturating_sub(at));
    b[at..at + n].copy_from_slice(&s[..n]);
}

impl UdfWriter {
    fn sector_at(&mut self, sector: i64, b: &[u8]) {
        self.f.seek(SeekFrom::Start((sector * UDF_SECTOR) as u64)).expect("a seek");
        self.f.write_all(b).expect("a write");
    }

    /// Reserves a block of the metadata partition.
    fn meta_block(&mut self) -> usize {
        self.meta.push(vec![0u8; UDF_SECTOR as usize]);
        self.meta.len() - 1
    }

    /// Writes an extended file entry into a metadata block.
    fn entry(&mut self, block: usize, file_type: u8, size: i64, ad_type: u16, ads: &[u8]) {
        let b = &mut self.meta[block];
        udf_tag(b, 266, block as u32);
        b[16 + 11] = file_type;
        b[16 + 18..16 + 20].copy_from_slice(&ad_type.to_le_bytes());
        b[56..64].copy_from_slice(&(size as u64).to_le_bytes());
        le32_at(b, 212, ads.len() as u32);
        copy_max(b, 216, ads);
        udf_seal(b, 216 + ads.len());
    }

    /// Gives a file's data room in the physical partition and returns its allocation descriptors
    /// (long, naming partition 0).
    fn place(&mut self, f: &UdfFile) -> Vec<u8> {
        let mut size = f.size;
        if let Some(d) = &f.data {
            size = d.len() as i64;
            let at = self.part + self.next;
            self.sector_at(at, d);
        } else if !f.head.is_empty() {
            let at = self.part + self.next;
            self.sector_at(at, &f.head);
        }
        let mut ads = Vec::new();
        const MAX_EXTENT: i64 = 0x3fff_f800; // the most one descriptor holds, in whole sectors
        let (mut left, mut block) = (size, self.next);
        while left > 0 {
            let l = left.min(MAX_EXTENT);
            ads.extend(udf_long_ad(l as u32, block as u32, 0));
            let e = self.extents.entry(f.path.clone()).or_default();
            e.push(block);
            e.push(l);
            block += (l + UDF_SECTOR - 1) / UDF_SECTOR;
            left -= l;
        }
        self.next += (size + UDF_SECTOR - 1) / UDF_SECTOR + 16; // a gap, as between files on a disc
        ads
    }

    /// Writes a file's entry and returns its metadata block.
    fn file_entry(&mut self, f: &UdfFile) -> usize {
        let block = self.meta_block();
        if let Some(d) = &f.data
            && self.opt.embed.contains(&f.path.to_uppercase())
            && (d.len() as i64) < UDF_SECTOR - 216
        {
            self.entry(block, 5, d.len() as i64, 3, d);
            return block;
        }
        let mut ads = self.place(f);
        let size = f.data.as_ref().map_or(f.size, |d| d.len() as i64);
        let n = self.opt.chain_ads;
        if n > 0 && ads.len() > n * 16 {
            // The first descriptors, then one of type 3 naming a block of the metadata partition
            // that holds the rest.
            let more = self.meta_block();
            let rest = ads[n * 16..].to_vec();
            udf_tag(&mut self.meta[more], 258, more as u32);
            le32_at(&mut self.meta[more], 20, rest.len() as u32);
            copy_max(&mut self.meta[more], 24, &rest);
            udf_seal(&mut self.meta[more], 24 + rest.len());
            ads.truncate(n * 16);
            ads.extend(udf_long_ad(3 << 30 | UDF_SECTOR as u32, more as u32, 1));
        }
        self.entry(block, 5, size, 1, &ads);
        block
    }

    /// Writes a directory and everything under it; returns its block.
    fn dir(&mut self, prefix: &str, files: &[&UdfFile], parent: Option<usize>) -> usize {
        let block = self.meta_block();
        let parent = parent.unwrap_or(block);
        let fid = |name: &str, chars: u8, icb: usize| -> Vec<u8> {
            let mut nb = Vec::new();
            if !name.is_empty() {
                nb.push(8);
                nb.extend(name.as_bytes());
            }
            let mut e = vec![0u8; 38];
            udf_tag(&mut e, 257, 0);
            e[16..18].copy_from_slice(&1u16.to_le_bytes());
            e[18] = chars;
            e[19] = nb.len() as u8;
            e[20..36].copy_from_slice(&udf_long_ad(UDF_SECTOR as u32, icb as u32, 1));
            e.extend(nb);
            while !e.len().is_multiple_of(4) {
                e.push(0);
            }
            e
        };
        let mut data = fid("", 8 | 2, parent);
        let mut subs: BTreeMap<String, Vec<&UdfFile>> = BTreeMap::new();
        for f in files {
            let rest = f.path.strip_prefix(prefix).unwrap_or(&f.path);
            if let Some(i) = rest.find('/') {
                subs.entry(rest[..i].to_string()).or_default().push(f);
                continue;
            }
            let eb = self.file_entry(f);
            data.extend(fid(rest, 0, eb));
        }
        for (n, fs) in &subs {
            let sub = self.dir(&format!("{prefix}{n}/"), fs, Some(block));
            data.extend(fid(n, 2, sub));
        }
        // The directory's own data: blocks of the metadata partition. Each descriptor in it is
        // sealed, with the block it begins in as its location.
        let first = self.meta.len();
        let mut pos = 0;
        while pos + 38 <= data.len() {
            let l =
                (38 + usize::from(u16::from_le_bytes([data[pos + 36], data[pos + 37]])) + usize::from(data[pos + 19])).next_multiple_of(4);
            data[pos + 12..pos + 16].copy_from_slice(&((first + pos / UDF_SECTOR as usize) as u32).to_le_bytes());
            udf_seal(&mut data[pos..], l);
            pos += l;
        }
        let mut off = 0;
        while off < data.len() {
            let db = self.meta_block();
            let end = (off + UDF_SECTOR as usize).min(data.len());
            self.meta[db][..end - off].copy_from_slice(&data[off..end]);
            off += UDF_SECTOR as usize;
        }
        let mut ad = vec![0u8; 8];
        ad[0..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
        ad[4..8].copy_from_slice(&(first as u32).to_le_bytes());
        self.entry(block, 4, data.len() as i64, 0, &ad);
        block
    }
}

/// Writes the files into a UDF 2.50 image (the layout a Blu-ray uses, with a physical partition,
/// a metadata partition holding every directory and file entry, and a mirror of it, extended
/// file entries, and long allocation descriptors that a file of many gigabytes needs several
/// of). Stream files are holes in a sparse file unless the file has bytes, so an image the size
/// of an Ultra HD disc costs a few kilobytes. Descriptor tags carry their identifier,
/// location, checksum and CRC (ECMA-167 3/7.2), so a strict reader takes the image too. Returns where each
/// file's data lies (byte offset and length pairs) for checking.
pub fn write_udf_image(path: &Path, label: &str, files: &[UdfFile], opt: &UdfOptions) -> BTreeMap<String, Vec<i64>> {
    let f = std::fs::File::create(path).expect("an image file");
    let mut w = UdfWriter { f, part: 288, meta: Vec::new(), next: 0, opt: opt.clone(), extents: BTreeMap::new() };
    // The metadata partition is built in memory first: its size decides where file data may
    // start. File data goes after room for it and its mirror; 4,096 blocks hold more entries than
    // any test disc has.
    const META_ROOM: i64 = 16384;
    w.next = 2 + 2 * META_ROOM;
    let fsd = w.meta_block();
    udf_tag(&mut w.meta[fsd], 256, 0);
    let refs: Vec<&UdfFile> = files.iter().collect();
    let root = w.dir("", &refs, None);
    let ad = udf_long_ad(UDF_SECTOR as u32, root as u32, 1);
    copy_max(&mut w.meta[fsd], 400, &ad);
    udf_domain_id(&mut w.meta[fsd], 416);
    udf_seal(&mut w.meta[fsd], 512);
    assert!(w.meta.len() as i64 <= META_ROOM, "{} metadata blocks", w.meta.len());
    for i in 0..w.meta.len() {
        let b = w.meta[i].clone();
        w.sector_at(w.part + 2 + i as i64, &b);
        w.sector_at(w.part + 2 + META_ROOM + i as i64, &b);
    }
    // The metadata file and its mirror: entries in the physical partition whose one extent is
    // the blocks above.
    for (i, at) in [2i64, 2 + META_ROOM].into_iter().enumerate() {
        let mut b = vec![0u8; UDF_SECTOR as usize];
        let mut ad = vec![0u8; 8];
        ad[0..4].copy_from_slice(&((w.meta.len() as i64 * UDF_SECTOR) as u32).to_le_bytes());
        ad[4..8].copy_from_slice(&(at as u32).to_le_bytes());
        udf_tag(&mut b, 266, i as u32);
        b[16 + 11] = (250 + i) as u8;
        b[56..64].copy_from_slice(&((w.meta.len() as i64 * UDF_SECTOR) as u64).to_le_bytes());
        le32_at(&mut b, 212, 8);
        b[216..224].copy_from_slice(&ad);
        udf_seal(&mut b, 224);
        if i == 0 && opt.break_metadata_file {
            b = vec![0u8; UDF_SECTOR as usize];
        }
        w.sector_at(w.part + i as i64, &b);
    }
    // Volume recognition, the volume descriptors and the anchor.
    for (i, id) in ["BEA01", "NSR03", "TEA01"].iter().enumerate() {
        let mut b = vec![0u8; UDF_SECTOR as usize];
        b[1..1 + id.len()].copy_from_slice(id.as_bytes());
        b[6] = 1;
        w.sector_at(16 + i as i64, &b);
    }
    let sec = UDF_SECTOR as usize;
    let mut pvd = vec![0u8; sec];
    udf_tag(&mut pvd, 1, 32);
    pvd[24] = 8;
    copy_max(&mut pvd, 25, label.as_bytes());
    pvd[55] = (label.len() + 1) as u8;
    let mut pd = vec![0u8; sec];
    udf_tag(&mut pd, 5, 33);
    copy_max(&mut pd, 25, b"+NSR03"); // the partition's contents: a UDF file system
    le32_at(&mut pd, 188, w.part as u32);
    le32_at(&mut pd, 192, w.next as u32);
    let mut lvd = vec![0u8; sec];
    udf_tag(&mut lvd, 6, 34);
    le32_at(&mut lvd, 212, UDF_SECTOR as u32);
    udf_domain_id(&mut lvd, 216);
    copy_max(&mut lvd, 248, &udf_long_ad(UDF_SECTOR as u32, 0, 1)); // the file set descriptor: block 0 of the metadata partition
    le32_at(&mut lvd, 264, 6 + 64);
    le32_at(&mut lvd, 268, 2);
    lvd[440] = 1;
    lvd[441] = 6; // type 1: the physical partition, number 0
    let m = 446;
    lvd[m] = 2;
    lvd[m + 1] = 64; // type 2: the metadata partition
    copy_max(&mut lvd, m + 5, b"*UDF Metadata Partition");
    lvd[m + 28..m + 30].copy_from_slice(&0x0250u16.to_le_bytes());
    le32_at(&mut lvd, m + 40, 0); // the metadata file's entry
    le32_at(&mut lvd, m + 44, 1); // its mirror's
    le32_at(&mut lvd, m + 48, 0xffff_ffff);
    let mut td = vec![0u8; sec];
    udf_tag(&mut td, 8, 35);
    // The volume descriptors are 512 bytes long, the logical volume's 440 and its partition maps.
    for (b, len) in [(&mut pvd, 512), (&mut pd, 512), (&mut lvd, 440 + 6 + 64), (&mut td, 512)] {
        udf_seal(b, len);
    }
    for (i, b) in [pvd, pd, lvd, td].iter().enumerate() {
        w.sector_at(32 + i as i64, b);
    }
    let mut avdp = vec![0u8; sec];
    udf_tag(&mut avdp, 2, 256);
    le32_at(&mut avdp, 16, 4 * UDF_SECTOR as u32);
    le32_at(&mut avdp, 20, 32);
    udf_seal(&mut avdp, 512);
    w.sector_at(256, &avdp);
    w.f.set_len(((w.part + w.next + 257) * UDF_SECTOR) as u64).expect("a sparse file");
    let mut out: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (p, e) in &w.extents {
        for pair in e.chunks(2) {
            out.entry(p.clone()).or_default().extend([(w.part + pair[0]) * UDF_SECTOR, pair[1]]);
        }
    }
    out
}

impl SynDisc {
    /// Lists the disc's files for an image: the program files with their bytes, the stream files
    /// in the order the clips lie on the disc. With `whole`, the stream files are holes of the
    /// size the clips say.
    pub fn udf_files(&self, whole: bool) -> Vec<UdfFile> {
        let mut files: Vec<UdfFile> =
            self.structures().into_iter().map(|(path, d)| UdfFile { path, data: Some(d), ..Default::default() }).collect();
        for n in &self.order {
            let c = &self.clips[n];
            if c.size == -1 {
                continue;
            }
            let path = format!("BDMV/STREAM/{n}.m2ts");
            files.push(if whole {
                UdfFile { path, data: None, size: c.file_size(), head: stream(64) }
            } else {
                UdfFile { path, data: Some(stream((c.file_size() / 192) as usize)), ..Default::default() }
            });
        }
        files
    }

    /// Writes the disc as a UDF image named `name` in a new temporary folder.
    pub fn write_udf(&self, label: &str, whole: bool, opt: &UdfOptions) -> (TempDir, PathBuf, BTreeMap<String, Vec<i64>>) {
        let dir = TempDir::new();
        let img = dir.path().join("synthetic.iso");
        let where_ = write_udf_image(&img, label, &self.udf_files(whole), opt);
        (dir, img, where_)
    }
}

// ---------------------------------------------------------------- discs for other projects' tests

/// The folder synthetic discs are written to when exporting them.
pub const ENV_SYNTH_OUT: &str = "WITTYBLURAY_SYNTH_OUT";

/// One exported disc and its right answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SynthDisc {
    pub name: String,
    /// The disc, relative to the list: a folder holding BDMV, or an image file.
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub image: bool,
    /// The feature: every scenario has one.
    pub main: i32,
    /// The clips of the feature in the order they play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub film: Vec<String>,
    pub feature_sec: f64,
    pub chapters: i32,
    /// The playlists of the film's cuts, longest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editions: Vec<i32>,
    /// The playlists of a TV disc's episodes in viewing order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub episodes: Vec<i32>,
    /// The playlist that plays every episode, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_all: Option<i32>,
    /// Where each part of the play-all playlist starts.
    #[serde(rename = "playAllStartsSec", default, skip_serializing_if = "Vec::is_empty")]
    pub play_all_starts: Vec<f64>,
    pub decoys: i32,
    pub playlists: i32,
}

/// The scenarios written out, by name: (name, slug, as a folder, as an image).
pub const EXPORTED: &[(&str, &str, bool, bool)] = &[
    ("a plain film with extras", "simple", true, false),
    ("1000 permuted decoys, the clock runs through the film", "decoys1000", true, true),
    ("seamless branching: theatrical and extended cuts sharing clips, each with permuted decoys", "editions", false, true),
    ("a TV disc: episodes in playlists out of order, a play-all, and decoys of it", "tv", true, false),
    ("a TV disc with only a play-all playlist", "playall", true, false),
    ("500 permuted decoys, only the HDMV program tells (a register chosen in first play)", "program", true, false),
    ("everything at once: two cuts, 1000 decoys of every kind, forced trailers, a register-chosen title", "everything", false, true),
];

/// Writes a small synthetic disc (a film of six clips as playlist 800 that first play leads to,
/// twelve decoys, two extras) as a BDMV folder and returns the folder and the feature's playlist
/// number.
pub fn synth_folder(seed: i64) -> (TempDir, i32) {
    let (s, _) = small_disc(seed);
    (s.write_folder(), 800)
}

/// Writes the same disc as a UDF 2.50 image; returns the folder it is in, the image and the
/// feature's playlist number.
pub fn synth_image(seed: i64) -> (TempDir, PathBuf, i32) {
    let (s, _) = small_disc(seed);
    let (dir, img, _) = s.write_udf("SYNTH_DISC", false, &UdfOptions::default());
    (dir, img, 800)
}

// ---------------------------------------------------------------- fuzzing without a fuzzer

/// The seeds of a parser's fuzzer: the file, the file cut short in a few places, and the file
/// with its early length and address fields at their extremes.
pub fn fuzz_seeds(b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![b.to_vec()];
    for n in [b.len() / 4, b.len() / 2, b.len().saturating_sub(1)] {
        if n > 0 && n < b.len() {
            out.push(b[..n].to_vec());
        }
    }
    for at in [8usize, 12, 16] {
        if at + 4 <= b.len() {
            let mut c = b.to_vec();
            put32(&mut c, at, 0xffff_fff0);
            out.push(c);
        }
    }
    out
}

/// Runs `f` on every seed and on `n` inputs made from them by changing, cutting, or adding bytes
/// (from a fixed random seed, so a failure repeats). The deterministic stand-in for a fuzzer.
pub fn fuzz_run(seeds: &[Vec<u8>], n: usize, mut f: impl FnMut(&[u8])) {
    for s in seeds {
        f(s);
    }
    if seeds.is_empty() {
        return;
    }
    let mut r = Rnd::new(0x5eed);
    for _ in 0..n {
        let mut b = seeds[r.intn(seeds.len())].clone();
        for _ in 0..1 + r.intn(4) {
            match r.intn(8) {
                0 if !b.is_empty() => {
                    let k = r.intn(b.len());
                    b.truncate(k);
                }
                1 => {
                    let k = r.intn(b.len() + 1);
                    b.insert(k, r.next_u64() as u8);
                }
                2 if b.len() >= 4 => {
                    let k = r.intn(b.len() - 3);
                    let v = [0xffff_ffffu32, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0, 0][r.intn(5)];
                    put32(&mut b, k, v);
                }
                _ if !b.is_empty() => {
                    let k = r.intn(b.len());
                    b[k] = r.next_u64() as u8;
                }
                _ => {}
            }
        }
        f(&b);
    }
}

/// A disc of every structure the fuzzers seed from: a film with angles, a 3D table, a menu
/// stream, entry-point maps, a BD-J object and decoys.
pub fn fuzz_seed_disc() -> (SynDisc, BTreeMap<String, Vec<u8>>) {
    let mut s = new_syn(99);
    let film = s.film(6, 300.0, Evidence { carry: true, ..Default::default() });
    let (a0, a2) = (film[0].clone(), film[2].clone());
    let p = s.feature(1, &film);
    p.ss = true;
    p.hdr = 1;
    p.dv = true;
    p.items[1].angles = vec![a0, a2];
    p.items[2].ig = true;
    s.decoys(&film, 3, 2, &["permute", "repeat", "dust"]);
    s.objs = vec![
        MovieObject {
            commands: vec![play(1), move_(7, 2), Command { op: 0x5040_0003, dst: 7, src: 1 }, jump_title(1)],
            ..Default::default()
        },
        MovieObject {
            resume_intention: true,
            commands: vec![
                Command { op: 0x4840_0200, dst: 7, src: 3 },
                Command { op: 0x2200_0000, dst: 7, src: 0 },
                Command { op: 0x2081_0000, dst: 0, src: 0 },
                Command { op: 0x2182_0000, dst: 0, src: 0 },
            ],
            ..Default::default()
        },
    ];
    s.titles = vec![hdmv(1), IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() }];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), syn_bdjo("00000", &[1, 2]));
    let files = s.structures();
    (s, files)
}
