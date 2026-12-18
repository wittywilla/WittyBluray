// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Opening a disc: an .iso/.img image or a folder that holds BDMV, read through
//! `witty_disc_fs::DiscFs` so the same engine runs on a local path and on a host's item files.
//! The disc's program (index, movie objects), playlists and clip information are read at once;
//! the stream files are only ever described as byte extents, never copied.
//!
//! Nothing is ever decrypted. An encrypted disc opens (so it can be described and refused with
//! words) but `Disc::encrypted` is set, and whoever plays refuses it.

use crate::bdjstatic::BDJHints;
use crate::clpi::{Clip, parse_clip};
use crate::consistency::Inconsistency;
use crate::index::{Index, IndexObject, ObjectKind, parse_index};
use crate::meta::DiscMeta;
use crate::mobj::{MovieObject, parse_movie_objects};
use crate::mpls::{AngleClip, Mark, PlayItem, Playlist, StnCache, Stream, parse_playlist_cached};
use crate::sound::{Sounds, parse_sounds};
use crate::ts::{ClipReader, PACKET_SIZE};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use witty_disc_fs::{DiscFs, FolderFs, ImageFs, key};
use witty_isofs::Image;

/// Bounds how much of any .bdmv/.mpls/.clpi file is read.
pub const MAX_STRUCTURE_BYTES: i64 = 16 << 20;

/// A byte range of a stream file: inside the image, or a file on disk when the disc is a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileExtent {
    /// The file the bytes are in: the image, or the stream file.
    pub path: String,
    /// Where the range starts.
    pub offset: i64,
    /// How many bytes it covers.
    pub length: i64,
}

/// Abstracts an image, a BDMV folder or anything else that holds a disc's files.
pub trait Source: Send + Sync {
    /// Reads a file, at most `max` bytes of it. `name` is relative to the disc root, e.g.
    /// `BDMV/index.bdmv`, and found ignoring case.
    fn read_file(&self, name: &str, max: i64) -> Result<Vec<u8>>;
    /// Where a stream file's bytes lie.
    fn extents(&self, name: &str) -> Result<Vec<FileExtent>>;
    /// Where a stream file's bytes lie for a reader outside the engine (a player's demuxer, the
    /// host's transcoder): the file the offsets count in, and the file's bytes in order. A source
    /// that cannot say more than `extents` does gives those, from the first extent's file.
    fn place(&self, name: &str) -> Result<witty_disc_fs::Place> {
        let ext = self.extents(name)?;
        let source = ext.first().map(|e| e.path.clone()).unwrap_or_default();
        Ok(witty_disc_fs::Place { source, extents: ext.iter().map(|e| witty_isofs::Extent::new(e.offset, e.length)).collect() })
    }
    /// The names of the files in a folder of the disc, sorted.
    fn list(&self, dir: &str) -> Result<Vec<String>>;
    /// The path of every file of the disc, sorted.
    fn files(&self) -> Vec<String>;
    /// A positioned reader over a file's logical bytes.
    fn open(&self, name: &str) -> Result<Arc<dyn Image>>;
    /// The volume label, or the folder's name; empty when there is none.
    fn label(&self) -> String {
        String::new()
    }
    /// Says what the source is, for messages.
    fn describe(&self) -> String;
    /// Releases the source.
    fn close(&self) -> Result<()> {
        Ok(())
    }
}

fn not_on_disc(name: &str) -> Error {
    Error::other(format!("{name}: not on this disc"))
}

/// A `Source` over a `witty_disc_fs::DiscFs`.
pub struct FsSource {
    fs: Box<dyn DiscFs>,
    /// For an image: the file extents inside it.
    disc: Option<Arc<witty_isofs::Disc>>,
    /// For a folder: where it is on this computer.
    root: Option<PathBuf>,
    describe: String,
}

impl FsSource {
    /// A source over an image; stream files' extents come from the image.
    pub fn from_image_fs(fs: ImageFs, describe: &str) -> Self {
        let disc = Some(fs.disc().clone());
        Self { fs: Box::new(fs), disc, root: None, describe: describe.to_string() }
    }

    /// A source over a folder on this computer.
    pub fn from_folder_fs(fs: FolderFs, root: &Path) -> Self {
        Self { fs: Box::new(fs), disc: None, root: Some(root.to_path_buf()), describe: root.display().to_string() }
    }

    /// A source over any `DiscFs`, such as a host's item files. A stream file's extent is the
    /// whole file; an image given this way has no extents of its stream files.
    pub fn from_fs(fs: Box<dyn DiscFs>, describe: &str) -> Self {
        Self { fs, disc: None, root: None, describe: describe.to_string() }
    }
}

impl Source for FsSource {
    fn read_file(&self, name: &str, max: i64) -> Result<Vec<u8>> {
        let e = self.fs.find(name).ok_or_else(|| not_on_disc(name))?;
        let n = e.size.min(max).max(0);
        let r = self.fs.open(&e.path)?;
        let mut buf = vec![0u8; usize::try_from(n).unwrap_or(0)];
        let got = r.read_at(&mut buf, 0)?;
        buf.truncate(got);
        Ok(buf)
    }

    fn extents(&self, name: &str) -> Result<Vec<FileExtent>> {
        let e = self.fs.find(name).ok_or_else(|| not_on_disc(name))?;
        if let Some(disc) = &self.disc {
            let f = disc.find(name).filter(|f| !f.is_dir).ok_or_else(|| not_on_disc(name))?;
            let mut out = Vec::with_capacity(f.extents.len());
            for x in &f.extents {
                // A part of the file the disc doesn't record (WittyDisc gives it no place on the
                // image, offset -1) can't be streamed from the image as it lies.
                if x.offset < 0 {
                    return Err(Error::other(format!("{name}: part of it isn't recorded on the disc")));
                }
                out.push(FileExtent { path: self.describe.clone(), offset: x.offset, length: x.length });
            }
            return Ok(out);
        }
        if self.fs.is_image() {
            // An image opened as a `DiscFs` says where its files lie itself.
            let place = self.fs.place(name)?;
            let mut out = Vec::with_capacity(place.extents.len());
            for x in &place.extents {
                if x.offset < 0 || x.zero {
                    return Err(Error::other(format!("{name}: part of it isn't recorded on the disc")));
                }
                out.push(FileExtent { path: place.source.clone(), offset: x.offset, length: x.length });
            }
            return Ok(out);
        }
        let path = match &self.root {
            Some(r) => r.join(&e.path).display().to_string(),
            None => e.path.clone(),
        };
        Ok(vec![FileExtent { path, offset: 0, length: e.size }])
    }

    fn place(&self, name: &str) -> Result<witty_disc_fs::Place> {
        Ok(self.fs.place(name)?)
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        let want = key(dir);
        let mut out: Vec<String> = Vec::new();
        for e in self.fs.files() {
            let k = key(&e.path);
            let rest = if want.is_empty() { Some(k.as_str()) } else { k.strip_prefix(&format!("{want}/")) };
            if rest.is_some_and(|r| !r.contains('/')) {
                out.push(e.path.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string());
            }
        }
        out.sort();
        Ok(out)
    }

    fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = self.fs.files().iter().map(|e| e.path.clone()).collect();
        v.sort();
        v
    }

    fn open(&self, name: &str) -> Result<Arc<dyn Image>> {
        Ok(self.fs.open(name)?)
    }

    fn label(&self) -> String {
        self.fs.label().to_string()
    }

    fn describe(&self) -> String {
        self.describe.clone()
    }
}

/// Where a disc keeps its files. Blu-ray discs use long names under BDMV; AVCHD discs and
/// camcorder cards use 8.3 names, often under PRIVATE/AVCHD; recordings use a BDAV folder.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub(crate) root: String,
    pub(crate) index: &'static str,
    pub(crate) mobj: &'static str,
    /// File extensions, in order of preference.
    pub(crate) playlists: &'static [&'static str],
    pub(crate) clips: &'static [&'static str],
    pub(crate) streams: &'static [&'static str],
}

const LONG_NAMES: Layout = Layout {
    root: String::new(),
    index: "index.bdmv",
    mobj: "MovieObject.bdmv",
    playlists: &[".mpls"],
    clips: &[".clpi"],
    streams: &[".m2ts", ".mts", ".m2t"],
};
const SHORT_NAMES: Layout = Layout {
    root: String::new(),
    index: "INDEX.BDM",
    mobj: "MOVIEOBJ.BDM",
    playlists: &[".mpl", ".mpls"],
    clips: &[".cpi", ".clpi"],
    streams: &[".mts", ".m2ts", ".m2t"],
};

/// Looks for a disc's structure in the places discs and cards put it.
fn find_layout(exists: &dyn Fn(&str) -> bool) -> Option<Layout> {
    for root in ["BDMV", "PRIVATE/AVCHD/BDMV", "AVCHD/BDMV", "PRIVATE/SONY/AVCHD/BDMV"] {
        for mut l in [LONG_NAMES, SHORT_NAMES] {
            if exists(&format!("{root}/{}", l.index)) {
                l.root = root.to_string();
                return Some(l);
            }
        }
    }
    for root in ["BDAV", "BDMV"] {
        // a recording, or a disc with no program left
        if exists(&format!("{root}/CLIPINF")) || exists(&format!("{root}/info.bdav")) {
            let mut l = LONG_NAMES;
            l.root = root.to_string();
            return Some(l);
        }
    }
    None
}

/// An opened Blu-ray.
#[derive(Default)]
pub struct Disc {
    /// Where the disc's files come from. `None` only on a disc put together by hand.
    pub source: Option<Box<dyn Source>>,
    /// The volume label or folder name.
    pub label: String,
    /// index.bdmv (empty when unreadable).
    pub index: Index,
    /// MovieObject.bdmv.
    pub movie_objects: Vec<MovieObject>,
    /// The playlists, by number.
    pub playlists: BTreeMap<i32, Arc<Playlist>>,
    /// The clips' information, by name.
    pub clips: BTreeMap<String, Arc<Clip>>,
    /// The disc's streams are scrambled (AACS or otherwise). The engine never decrypts anything:
    /// such discs are refused for playback. An AACS folder alone does not count, because a
    /// decrypted copy usually keeps it; what matters is whether the video is readable.
    pub encrypted: bool,
    /// The disc has an AACS folder.
    pub aacs_folder: bool,
    /// It has a BD+ program (BDSVM). The engine does not run BD+ either; on such a copy some of
    /// the picture may be damaged by design, which only the disc's own conversion repairs.
    pub bd_plus: bool,
    /// Structures that could not be read from the disc or their backups, and which were done without.
    pub damaged: Vec<String>,
    /// A BDAV or similar recording with no disc program; each clip was made a playlist.
    pub recording: bool,
    /// The disc has 3D (MVC) content: an SSIF folder, a dependent view stream, or the index's 3D flag.
    pub stereo3d: bool,
    /// The disc's first play, top menu or a title is a BD-J (Java) program.
    pub bdj: bool,
    /// The structures read from the BACKUP folder because the first copy was missing, damaged,
    /// or contradicted the rest of the disc where the backup did not.
    pub from_backup: Vec<String>,
    /// Remarks on how the disc was read that are not damage: a backup that differs from the
    /// first copy, a copy with no disc program, structures left out because the disc holds more
    /// than a disc can.
    pub notes: Vec<String>,
    /// The copy has playlists and clips but neither index.bdmv nor MovieObject.bdmv (a "movie
    /// only" copy). There is no disc program to run or read; the playlists' structure alone
    /// decides the feature.
    pub movie_only: bool,

    pub(crate) layout: Layout,
    pub(crate) stn: StnCache,
    pub(crate) cons: OnceLock<Vec<Inconsistency>>,
    pub(crate) meta: OnceLock<Option<DiscMeta>>,
    /// What the static look at the BD-J programs found, worked out once per disc.
    pub(crate) bdj_hints: OnceLock<Option<BDJHints>>,
    /// The disc's button sounds, read once.
    pub(crate) sounds: OnceLock<Option<Sounds>>,
    /// The main playlist's number, worked out once per disc.
    pub main: OnceLock<Option<i32>>,
    pub(crate) sizes: OnceLock<Sizes>,
}

#[derive(Debug, Default)]
pub(crate) struct Sizes {
    sizes: HashMap<String, i64>,
    /// Where each clip begins when they all lie in one image.
    offsets: Option<HashMap<String, i64>>,
}

impl std::fmt::Debug for Disc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Disc")
            .field("label", &self.label)
            .field("playlists", &self.playlists.len())
            .field("clips", &self.clips.len())
            .field("encrypted", &self.encrypted)
            .finish()
    }
}

/// Opens an image file or a disc folder (the folder that contains BDMV, or BDMV itself).
pub fn open(p: impl AsRef<Path>) -> Result<Disc> {
    let p = p.as_ref();
    let st = std::fs::metadata(p)?;
    if st.is_dir() {
        let mut dir = p.to_path_buf();
        let base = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if (base.eq_ignore_ascii_case("BDMV") || base.eq_ignore_ascii_case("BDAV"))
            && let Some(parent) = dir.parent()
        {
            dir = parent.to_path_buf();
        }
        let fs = FolderFs::open(&dir)?;
        let src = FsSource::from_folder_fs(fs, &dir);
        open_with(Box::new(src), &format!("{}: no BDMV/index.bdmv (not a Blu-ray folder)", p.display()))
    } else {
        let fs = ImageFs::open(p)?;
        let src = FsSource::from_image_fs(fs, &p.display().to_string());
        open_with(Box::new(src), &format!("{}: no BDMV/index.bdmv (not a Blu-ray image)", p.display()))
    }
}

/// Opens a disc from any `DiscFs`: a host's item files, or one of the caller's own. The disc is
/// laid out as on a Blu-ray, with BDMV at the root.
pub fn open_fs(fs: Box<dyn DiscFs>) -> Result<Disc> {
    let describe = fs.label().to_string();
    open_source(Box::new(FsSource::from_fs(fs, &describe)))
}

/// Opens a disc from any `Source`: a reader of the caller's own (a network share, an archive, a
/// test's synthetic disc). The disc is laid out as on a Blu-ray, with BDMV at the root.
pub fn open_source(src: Box<dyn Source>) -> Result<Disc> {
    let msg = format!("{}: no BDMV/index.bdmv (not a Blu-ray)", src.describe());
    open_with(src, &msg)
}

fn open_with(src: Box<dyn Source>, not_bluray: &str) -> Result<Disc> {
    let layout = find_layout(&|n: &str| {
        if src.list(n).is_ok_and(|v| !v.is_empty()) {
            return true;
        }
        let (dir, base) = n.rsplit_once('/').unwrap_or(("", n));
        src.list(dir).unwrap_or_default().iter().any(|f| f.eq_ignore_ascii_case(base))
    })
    .ok_or_else(|| Error::NotBluray(not_bluray.to_string()))?;
    let mut d = Disc { source: Some(src), layout, ..Default::default() };
    d.load()?;
    Ok(d)
}

fn ext_of(name: &str) -> &str {
    name.rfind('.').map_or("", |i| &name[i..])
}

/// The number in a structure file's name, if it has one of the extensions.
pub(crate) fn structure_number(name: &str, exts: &[&str]) -> Option<i32> {
    let e = ext_of(name);
    if !exts.iter().any(|x| e.eq_ignore_ascii_case(x)) {
        return None;
    }
    name[..name.len() - e.len()].parse().ok()
}

/// Reads a file of the disc's program, and its copy in the BACKUP folder (every Blu-ray has one)
/// when it is missing or does not parse. Says whether the copy was used.
fn read_structure_from<T>(src: &dyn Source, root: &str, rel: &str, mut parse: impl FnMut(&[u8]) -> Result<T>) -> Result<(T, bool)> {
    let first = src.read_file(&format!("{root}/{rel}"), MAX_STRUCTURE_BYTES).and_then(|b| parse(&b));
    match first {
        Ok(v) => Ok((v, false)),
        Err(e) => match read_backup_from(src, root, rel, parse) {
            Ok(v) => Ok((v, true)),
            Err(_) => Err(e),
        },
    }
}

/// Reads only the BACKUP copy of a structure.
fn read_backup_from<T>(src: &dyn Source, root: &str, rel: &str, mut parse: impl FnMut(&[u8]) -> Result<T>) -> Result<T> {
    let bb = src.read_file(&format!("{root}/BACKUP/{rel}"), MAX_STRUCTURE_BYTES)?;
    parse(&bb)
}

/// Names the files of a folder of the disc's program, with those only its backup still has.
fn list_structures(src: &dyn Source, root: &str, dir: &str, exts: &[&str]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for base in [format!("{root}/{dir}"), format!("{root}/BACKUP/{dir}")] {
        for n in src.list(&base).unwrap_or_default() {
            if structure_number(&n, exts).is_some() && seen.insert(n.to_uppercase()) {
                out.push(n);
            }
        }
    }
    out.sort();
    out
}

/// What a whole disc may make the engine keep in memory. A commercial disc with playlist
/// obfuscation has a few thousand playlists, a few hundred clips and some tens of thousands of
/// play items; these are many times that, and what is past them is left out and named in `notes`.
const MAX_DISC_PLAYLISTS: usize = 20000;
const MAX_DISC_CLIPS: usize = 20000;
const MAX_DISC_ITEMS: usize = 400000;
const MAX_DISC_MARKS: usize = 1 << 20;
/// In distinct stream tables.
const MAX_DISC_STREAMS: usize = 1 << 20;
const MAX_DISC_EP_ENTRIES: usize = 8 << 20;

impl Disc {
    pub(crate) fn src(&self) -> Result<&dyn Source> {
        self.source.as_deref().ok_or_else(|| Error::other("the disc has no source"))
    }

    /// Reads a file of the disc's program, from its backup copy if it is missing or damaged.
    /// Says whether the backup was used.
    pub(crate) fn read_structure<T>(&self, rel: &str, parse: impl FnMut(&[u8]) -> Result<T>) -> Result<(T, bool)> {
        read_structure_from(self.src()?, &self.layout.root, rel, parse)
    }

    fn load(&mut self) -> Result<()> {
        let Some(src) = self.source.take() else { return Err(Error::other("no source to open")) };
        let r = self.load_with(&*src);
        self.source = Some(src);
        r?;
        self.finish_load()
    }

    fn load_with(&mut self, src: &dyn Source) -> Result<()> {
        let lay = self.layout.clone();
        let root = lay.root.clone();
        self.label = src.label();
        let mut stn = StnCache::default();
        let (ix, ix_err) = match read_structure_from(src, &root, lay.index, parse_index) {
            Ok((v, back)) => {
                if back {
                    self.from_backup.push(lay.index.to_string());
                }
                (Some(v), false)
            }
            Err(_) => (None, true),
        };
        self.index = match ix {
            Some(v) => v,
            None => {
                // No readable program: the streams can still be played from their clips. Only a
                // recording is expected to be like this.
                if root == "BDAV" {
                    self.recording = true;
                }
                Index::default()
            }
        };
        let mo_err;
        match read_structure_from(src, &root, lay.mobj, parse_movie_objects) {
            Ok((v, back)) => {
                if back {
                    self.from_backup.push(lay.mobj.to_string());
                }
                self.movie_objects = v;
                mo_err = false;
            }
            Err(_) => {
                self.movie_objects = Vec::new();
                mo_err = true;
            }
        }
        if !self.recording {
            let mut names = src.list(&root).unwrap_or_default();
            names.extend(src.list(&format!("{root}/BACKUP")).unwrap_or_default());
            let has = |name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
            if ix_err && mo_err && !has(lay.index) && !has(lay.mobj) {
                self.movie_only = true;
                self.notes.push("This copy has no index.bdmv and no MovieObject.bdmv (a movie-only copy): there is no disc program, so the playlists' structure decides what the feature is.".into());
            } else {
                if ix_err {
                    self.damaged.push(lay.index.to_string());
                }
                if mo_err {
                    self.damaged.push(lay.mobj.to_string());
                }
            }
        }
        let (mut items, mut marks, mut left) = (0usize, 0usize, 0usize);
        for n in list_structures(src, &root, "PLAYLIST", lay.playlists) {
            let num = structure_number(&n, lay.playlists).unwrap_or(0);
            if self.playlists.len() >= MAX_DISC_PLAYLISTS
                || items >= MAX_DISC_ITEMS
                || marks >= MAX_DISC_MARKS
                || stn.streams >= MAX_DISC_STREAMS
            {
                left += 1;
                continue;
            }
            match read_structure_from(src, &root, &format!("PLAYLIST/{n}"), |b| parse_playlist_cached(num, b, &mut stn)) {
                Ok((pl, back)) => {
                    if back {
                        self.from_backup.push(format!("PLAYLIST/{n}"));
                    }
                    items += pl.items.len();
                    marks += pl.marks.len();
                    self.playlists.insert(num, Arc::new(pl));
                }
                Err(_) => self.damaged.push(n), // one damaged playlist should not stop the disc
            }
        }
        if left > 0 {
            self.notes
                .push(format!("{left} playlists were left out: the disc holds more playlists, play items or streams than a disc can."));
        }
        let (mut entries, mut left) = (0usize, 0usize);
        for n in list_structures(src, &root, "CLIPINF", lay.clips) {
            if self.clips.len() >= MAX_DISC_CLIPS {
                left += 1;
                continue;
            }
            let name = n[..n.len() - ext_of(&n).len()].to_string();
            match read_structure_from(src, &root, &format!("CLIPINF/{n}"), |b| parse_clip(&name, b)) {
                Ok((mut c, back)) => {
                    if back {
                        self.from_backup.push(format!("CLIPINF/{n}"));
                    }
                    entries += c.ep_maps.iter().map(|m| m.entries.len()).sum::<usize>();
                    if entries > MAX_DISC_EP_ENTRIES {
                        // Past the budget a clip keeps its length and time bases and loses its
                        // entry-point map; seeking in it starts from its head.
                        entries -= c.ep_maps.iter().map(|m| m.entries.len()).sum::<usize>();
                        c.ep_maps.clear();
                        c.warnings.push("entry-point map: left out, the disc's maps together are larger than a disc can hold".into());
                    }
                    self.clips.insert(c.name.clone(), Arc::new(c));
                }
                Err(_) => self.damaged.push(n),
            }
        }
        if left > 0 {
            self.notes.push(format!("{left} clips were left out: the disc holds more clips than a disc can."));
        }
        self.repair_from_backup(src, &mut stn);
        self.stn = stn;
        Ok(())
    }

    fn finish_load(&mut self) -> Result<()> {
        if self.playlists.is_empty() {
            // A recording, or a disc whose playlists are all gone: every clip plays by itself.
            self.synthesize_playlists();
            if !self.playlists.is_empty() && !self.recording {
                self.notes.push("No playlist could be read: each clip was made a playlist of its own.".into());
            }
        }
        if self.playlists.is_empty() {
            return Err(Error::other("the disc has no playlists"));
        }
        self.bdj = self.index.first_play.kind == ObjectKind::Bdj
            || self.index.top_menu.kind == ObjectKind::Bdj
            || self.index.titles.iter().any(|t| t.object.kind == ObjectKind::Bdj);
        let src = self.src()?;
        let ssif = src.list(&format!("{}/STREAM/SSIF", self.layout.root)).unwrap_or_default();
        let aacs = src.list("AACS").unwrap_or_default();
        let svm = src.list("BDSVM").unwrap_or_default();
        if !ssif.is_empty() || self.index.stereo3d || self.playlists.values().any(|p| p.stereo3d) {
            self.stereo3d = true;
        }
        self.aacs_folder = !aacs.is_empty();
        self.bd_plus = !svm.is_empty();
        let (scrambled, sampled) = self.streams_scrambled();
        self.encrypted = scrambled;
        if !sampled && self.aacs_folder {
            self.encrypted = true; // nothing could be checked: assume the worst
        }
        Ok(())
    }

    /// Counts what in a playlist contradicts the clips: play items whose clip has no
    /// information, or whose times lie outside the clip's time base.
    fn playlist_faults(&self, pl: &Playlist) -> usize {
        let mut n = 0;
        for it in &pl.items {
            match self.clips.get(&it.clip) {
                None => n += 1,
                Some(_) if it.out <= it.in_ => n += 1,
                Some(c) => {
                    let end = c.end_pts(it.stc_id);
                    if end > 0 && u64::from(it.out) > u64::from(end) + 45000 {
                        n += 1;
                    }
                }
            }
        }
        n
    }

    /// Looks again at structures that parsed but contradict the rest of the disc. A file can be
    /// damaged and still parse: a playlist with a clip name or a time flipped, an index that
    /// names movie objects that are not there. When the BACKUP copy parses and has fewer such
    /// faults, it is the one used. Only suspect files are read twice, so a clean disc with
    /// thousands of playlists opens no slower.
    fn repair_from_backup(&mut self, src: &dyn Source, stn: &mut StnCache) {
        let lay = self.layout.clone();
        let root = lay.root.clone();
        if !self.clips.is_empty() {
            let mut tried = 0;
            let pls: Vec<Arc<Playlist>> = self.playlists.values().cloned().collect();
            for pl in pls {
                let faults = self.playlist_faults(&pl);
                if faults == 0 || tried >= 4096 {
                    continue;
                }
                tried += 1;
                let num = pl.number;
                for ext in lay.playlists {
                    let rel = format!("PLAYLIST/{num:05}{ext}");
                    let Ok(bp) = read_backup_from(src, &root, &rel, |b| parse_playlist_cached(num, b, stn)) else { continue };
                    if self.playlist_faults(&bp) < faults {
                        self.playlists.insert(num, Arc::new(bp));
                        self.from_backup.push(rel);
                        self.notes.push(format!(
                            "Playlist {num:05} contradicts the clips it names and its BACKUP copy does not: the backup is used."
                        ));
                    }
                    break;
                }
            }
        }
        // The index and the movie objects go together: an index naming objects past the end of
        // MovieObject.bdmv is a mismatched or damaged pair.
        let bad = |ix: &Index, mo: &[MovieObject]| -> usize {
            let mut objs: Vec<&IndexObject> = vec![&ix.first_play, &ix.top_menu];
            objs.extend(ix.titles.iter().map(|t| &t.object));
            objs.iter().filter(|o| o.kind == ObjectKind::Hdmv && o.movie_object >= mo.len()).count()
        };
        let faults = bad(&self.index, &self.movie_objects);
        if faults > 0 {
            let bix = read_backup_from(src, &root, lay.index, parse_index);
            let bmo = read_backup_from(src, &root, lay.mobj, parse_movie_objects);
            let (mut best, mut pick) = (faults, 0);
            if let Ok(bmo) = &bmo
                && bad(&self.index, bmo) < best
            {
                best = bad(&self.index, bmo);
                pick = 1;
            }
            if let Ok(bix) = &bix
                && bad(bix, &self.movie_objects) < best
            {
                best = bad(bix, &self.movie_objects);
                pick = 2;
            }
            if let (Ok(bix), Ok(bmo)) = (&bix, &bmo)
                && bad(bix, bmo) < best
            {
                pick = 3;
            }
            if pick & 1 != 0
                && let Ok(bmo) = bmo
            {
                self.movie_objects = bmo;
                self.from_backup.push(lay.mobj.to_string());
            }
            if pick & 2 != 0
                && let Ok(bix) = bix
            {
                self.index = bix;
                self.from_backup.push(lay.index.to_string());
            }
            if pick != 0 {
                self.notes.push("The index names movie objects that MovieObject.bdmv does not have, and the BACKUP copies agree with each other: the backup is used.".into());
            } else {
                self.notes.push("The index names movie objects that MovieObject.bdmv does not have; those titles cannot run.".into());
            }
        } else if self.damaged.is_empty() && !self.movie_only && !self.recording {
            // A backup that differs from a first copy that reads well is worth a remark, nothing
            // more: the first copy is what a player uses.
            for rel in [lay.index, lay.mobj] {
                let a = src.read_file(&format!("{root}/{rel}"), MAX_STRUCTURE_BYTES);
                let b = src.read_file(&format!("{root}/BACKUP/{rel}"), MAX_STRUCTURE_BYTES);
                if let (Ok(a), Ok(b)) = (a, b)
                    && a != b
                {
                    self.notes.push(format!("{rel} and its BACKUP copy differ; the first copy is used."));
                }
            }
        }
    }

    /// Makes one playlist per clip, with the streams the clip itself lists.
    fn synthesize_playlists(&mut self) {
        let mut made = Vec::new();
        for (i, (n, c)) in self.clips.iter().enumerate() {
            if c.stc.is_empty() {
                continue;
            }
            let num = n.parse::<i32>().unwrap_or(i32::try_from(i).unwrap_or(0));
            let mut it = PlayItem {
                clip: n.clone(),
                codec: "M2TS".into(),
                stc_id: c.stc[0].id,
                in_: c.stc[0].start,
                out: c.stc[0].end,
                ..Default::default()
            };
            it.angles = vec![AngleClip { clip: n.clone(), codec: "M2TS".into(), stc_id: it.stc_id }];
            let (mut video, mut audio, mut pg) = (Vec::new(), Vec::new(), Vec::new());
            for p in &c.programs {
                for cs in &p.streams {
                    let mut st = Stream {
                        entry_type: 1,
                        pid: cs.pid,
                        coding: cs.coding,
                        format: cs.format,
                        rate: cs.rate,
                        lang: cs.lang.clone(),
                        dynamic_range: cs.dynamic_range,
                        color_space: cs.color_space,
                        ..Default::default()
                    };
                    match cs.coding {
                        0x01 | 0x02 | 0x1b | 0x24 | 0xea => {
                            st.kind = "video";
                            video.push(st);
                        }
                        0x03 | 0x04 | 0x80..=0x86 => {
                            st.kind = "audio";
                            audio.push(st);
                        }
                        0x90 => {
                            st.kind = "pg";
                            pg.push(st);
                        }
                        _ => {}
                    }
                }
            }
            it.video = video.into();
            it.audio = audio.into();
            it.pg = pg.into();
            let marks = vec![Mark { type_: 1, item: 0, time: it.in_, pid: 0xffff, duration: 0 }];
            let pl = Playlist {
                number: num,
                version: "0000".into(),
                playback_type: 1,
                random_access: true,
                items: vec![it],
                marks,
                ..Default::default()
            };
            made.push((num, pl));
        }
        for (num, pl) in made {
            self.playlists.insert(num, Arc::new(pl));
        }
    }

    /// Samples the feature's clips and the disc's largest ones, at the start and in the middle
    /// (a clear intro can front an encrypted film). Gives whether they are scrambled, and
    /// whether any stream could be read at all.
    fn streams_scrambled(&self) -> (bool, bool) {
        let mut clips: Vec<String> = Vec::new();
        for pl in self.playlists.values() {
            if let Some(it) = pl.items.first()
                && clips.len() < 2
                && !clips.contains(&it.clip)
            {
                clips.push(it.clip.clone());
            }
        }
        let mut by_size: Vec<&Arc<Clip>> = self.clips.values().collect();
        by_size.sort_by(|a, b| b.packets.cmp(&a.packets).then_with(|| a.name.cmp(&b.name)));
        for c in by_size.iter().take(3) {
            if !clips.contains(&c.name) {
                clips.push(c.name.clone());
            }
        }
        let mut sampled = false;
        for name in &clips {
            let Ok(ext) = self.clip_extents(name) else { continue };
            if ext.is_empty() {
                continue;
            }
            let Ok(img) = self.clip_image(name) else { continue };
            let total: i64 = ext.iter().map(|e| e.length).sum();
            let mut cr = ClipReader::new(img);
            for at in [0, total / 2 / ALIGNED_UNIT as i64 * ALIGNED_UNIT as i64] {
                let mut buf = vec![0u8; ALIGNED_UNIT * 8];
                let (n, _) = cr.read_at(&mut buf, at);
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
        }
        (false, sampled)
    }

    /// The disc's button sounds (BDMV/AUXDATA/sound.bdmv); `None` when it has none.
    pub fn sounds(&self) -> Option<&Sounds> {
        self.sounds
            .get_or_init(|| {
                let src = self.source.as_deref()?;
                let b = src.read_file(&format!("{}/AUXDATA/sound.bdmv", self.layout.root), MAX_STRUCTURE_BYTES).ok()?;
                parse_sounds(&b).ok()
            })
            .as_ref()
    }

    /// Returns a playlist by number.
    pub fn playlist(&self, n: i32) -> Option<&Arc<Playlist>> {
        self.playlists.get(&n)
    }

    /// Returns a clip's information by name.
    pub fn clip(&self, name: &str) -> Option<&Arc<Clip>> {
        self.clips.get(name)
    }

    /// Releases the disc's source.
    pub fn close(&self) -> Result<()> {
        self.source.as_ref().map_or(Ok(()), |s| s.close())
    }

    fn check_clip_name(name: &str) -> Result<()> {
        // A clip's name comes from a playlist: it is five digits, not a path.
        if name.contains(['/', '\\', ':', '.']) {
            return Err(Error::other(format!("bad clip name {name:?}")));
        }
        Ok(())
    }

    /// Returns the byte extents of a clip's stream file.
    pub fn clip_extents(&self, name: &str) -> Result<Vec<FileExtent>> {
        Self::check_clip_name(name)?;
        let src = self.src()?;
        let mut last = Error::other(format!("{name}: not on this disc"));
        for ext in self.layout.streams {
            match src.extents(&format!("{}/STREAM/{name}{ext}", self.layout.root)) {
                Ok(out) => return Ok(out),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Where a clip's stream file lies, as `DiscFs::place` says it: the file the offsets count in and
    /// its extents, a part the disc does not record being a zero extent.
    pub fn clip_place(&self, name: &str) -> Result<witty_disc_fs::Place> {
        Self::check_clip_name(name)?;
        let src = self.src()?;
        let mut last = Error::other(format!("{name}: not on this disc"));
        for ext in self.layout.streams {
            match src.place(&format!("{}/STREAM/{name}{ext}", self.layout.root)) {
                Ok(out) => return Ok(out),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Opens a clip's stream file for reading at positions.
    pub fn clip_image(&self, name: &str) -> Result<Arc<dyn Image>> {
        Self::check_clip_name(name)?;
        let src = self.src()?;
        let mut last = Error::other(format!("{name}: not on this disc"));
        for ext in self.layout.streams {
            match src.open(&format!("{}/STREAM/{name}{ext}", self.layout.root)) {
                Ok(out) => return Ok(out),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Lists playlists by number.
    pub fn sorted_playlists(&self) -> Vec<&Arc<Playlist>> {
        self.playlists.values().collect()
    }

    /// The playlist's length in seconds.
    pub fn playlist_duration(&self, pl: &Playlist) -> f64 {
        pl.items.iter().map(PlayItem::duration).sum()
    }

    /// Reads the size of every clip's stream file once (-1 when it has none).
    pub fn clip_file_sizes(&self) -> &HashMap<String, i64> {
        &self.size_info().sizes
    }

    /// Where each clip begins, when all the stream files lie in one image and there are several.
    pub fn clip_offsets(&self) -> Option<&HashMap<String, i64>> {
        self.size_info().offsets.as_ref()
    }

    fn size_info(&self) -> &Sizes {
        self.sizes.get_or_init(|| {
            if self.source.is_none() {
                return Sizes::default();
            }
            let mut m = HashMap::with_capacity(self.clips.len());
            let mut at = HashMap::with_capacity(self.clips.len());
            let mut file = String::new();
            let mut same = true;
            for n in self.clips.keys() {
                let Ok(ext) = self.clip_extents(n) else {
                    m.insert(n.clone(), -1);
                    continue;
                };
                m.insert(n.clone(), ext.iter().map(|e| e.length).sum());
                if let Some(first) = ext.first() {
                    if file.is_empty() {
                        file = first.path.clone();
                    }
                    if first.path != file || file.is_empty() {
                        same = false;
                    }
                    at.insert(n.clone(), first.offset);
                }
            }
            let offsets = (same && at.len() > 1).then_some(at);
            Sizes { sizes: m, offsets }
        })
    }

    /// Copies the disc's program files (not its video) into a folder laid out as the disc is,
    /// for a BD-J runtime that reads them as files. Every name is checked: a disc cannot place a
    /// file outside `dst`.
    pub fn export_program(&self, dst: &Path, max_bytes: i64) -> Result<()> {
        let src = self.src()?;
        let root = self.layout.root.to_uppercase() + "/";
        let mut total: i64 = 0;
        for name in src.files() {
            let up = name.to_uppercase();
            if !up.starts_with(&root) || up[root.len()..].starts_with("STREAM/") {
                continue;
            }
            let rel = format!("BDMV{}", &name[self.layout.root.len()..]).replace('\\', "/");
            let local = Path::new(&rel);
            if rel.is_empty() || !local.components().all(|c| matches!(c, Component::Normal(_))) {
                return Err(Error::other(format!("{rel:?} is not a file name a disc can have")));
            }
            let Ok(b) = src.read_file(&name, max_bytes) else { continue }; // one unreadable file should not stop the rest
            total += b.len() as i64;
            if total > max_bytes {
                return Err(Error::other("the disc's program files are too large"));
            }
            let p = dst.join(local);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, b)?;
        }
        Ok(())
    }
}

/// How AACS shows in a stream. Blu-ray streams are written in aligned units of 32 source packets
/// (6144 bytes), and only the first 16 bytes of an encrypted unit are in the clear: its first
/// packet header survives, with the copy-permission bits at its very start set, and every other
/// packet is noise with no sync byte. Damaged rips keep their sync bytes, and clear streams have
/// those bits at zero, so it takes both to call a unit encrypted.
pub(crate) const ALIGNED_UNIT: usize = 32 * PACKET_SIZE;

pub(crate) fn unit_encrypted(u: &[u8]) -> bool {
    if u.len() < ALIGNED_UNIT || u[0] & 0xc0 == 0 {
        return false;
    }
    let mut lost = 0;
    let mut i = PACKET_SIZE;
    while i + PACKET_SIZE <= ALIGNED_UNIT {
        if u[i + 4] != 0x47 {
            lost += 1;
        }
        i += PACKET_SIZE;
    }
    lost >= 16
}
