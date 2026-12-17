// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Asks a libbluray that the user has installed for a second opinion on a disc's navigation, and
//! compares it with WittyBluray's own reading.
//!
//! WittyBluray is an original implementation and contains no libbluray code; none is bundled,
//! linked or copied here either. When a libbluray shared library is found on the machine at run
//! time it is loaded (dlopen or LoadLibrary, through `libloading`: nothing is linked at build
//! time) and asked only for what it reads from the disc's unencrypted navigation files: the list
//! of playlists with their lengths, chapters and angles, and which one it would play as the
//! feature. Where it disagrees with WittyBluray, the disagreement is reported; WittyBluray's
//! answer is never replaced by it.
//!
//! It is never required, and exists only with the crate feature `libbluray`. Without the library,
//! [`available`] reports false, [`capability`] says why, and everything else works as before.
//!
//! Policy, which this module enforces rather than merely documents:
//!
//! - Nothing is decrypted, and no decryption library is involved. A disc is only handed to
//!   libbluray when WittyBluray has found its streams clear AND it has no AACS and no BDSVM folder
//!   at all. libbluray loads libaacs or libbdplus only for a disc that has those folders, so with
//!   this rule it never has a reason to; a decrypted copy that kept its AACS folder is refused
//!   here too, and is simply not cross-checked. `LIBAACS_PATH` and `LIBBDPLUS_PATH` are also
//!   pointed at a path that does not exist while libbluray is in use.
//! - No key file is ever passed, and no key database is read or shipped.
//! - `bd_read` and the other stream-reading calls are not bound at all: the only functions this
//!   module can call are `bd_get_version`, `bd_init`, `bd_open_disc`, `bd_get_titles`,
//!   `bd_get_main_title`, `bd_get_title_info`, `bd_free_title_info` and `bd_close`.
//! - Loading can be turned off (`WITTYBLURAY_LIBBLURAY=off`) or pointed at one file
//!   (`WITTYBLURAY_LIBBLURAY=/path/to/libbluray.so.2`).
//!
//! This is the one module of the crate that may use `unsafe`: calling into a C library cannot be
//! done without it. The unsafe code is in `load.rs` (the binding and the reading of the library's
//! records) and in one call that sets an environment variable; each block says why it is sound.
#![allow(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::heuristics::{RankOptions, Ranking, SecondOpinion, SecondOpinionTitle};
use crate::open::Disc;

mod load;

/// Why libbluray was not asked, or failed.
#[derive(Debug, thiserror::Error)]
pub enum LibError {
    /// No libbluray could be loaded (none installed, loading turned off, or a platform it can't
    /// be loaded on).
    #[error("libbluray: not available: {0}")]
    Unavailable(String),
    /// The disc is encrypted, or has an AACS or BD+ folder, and is not handed to libbluray.
    #[error("libbluray: the disc is encrypted or has an AACS or BD+ folder; nothing is decrypted, so it is not handed to libbluray")]
    Encrypted,
    /// The library or the disc failed in some other way.
    #[error("{0}")]
    Failed(String),
}

/// The environment variable that turns loading off ("off", "0", "no", "false") or names the one
/// library file to load.
pub const ENV_VAR: &str = "WITTYBLURAY_LIBBLURAY";

/// Where `LIBAACS_PATH` and `LIBBDPLUS_PATH` point while libbluray is in use: a path that does not
/// exist.
pub const NO_LIBRARY_PATH: &str = "/nonexistent/wittybluray-loads-no-decryption-library";

// Limits on what is taken from the library's answers.
const MAX_TITLES: u32 = 20000;
pub(crate) const MAX_CHAPTERS: u32 = 10000;

fn is_empty_str(s: &str) -> bool {
    s.is_empty()
}

fn is_empty<T>(v: &[T]) -> bool {
    v.is_empty()
}

/// Says whether a libbluray is there to ask.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cap {
    /// One was loaded.
    pub available: bool,
    /// Its version.
    #[serde(default, skip_serializing_if = "is_empty_str")]
    pub version: String,
    /// The library that was loaded.
    #[serde(default, skip_serializing_if = "is_empty_str")]
    pub path: String,
    /// Why not, when not available.
    #[serde(default, skip_serializing_if = "is_empty_str")]
    pub reason: String,
}

/// One of libbluray's titles (a playlist).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TitleInfo {
    /// The playlist's number.
    pub playlist: i32,
    /// Its playing time in seconds.
    #[serde(rename = "durationSec")]
    pub duration: f64,
    /// Its play items.
    pub clips: i32,
    /// Its chapters.
    pub chapters: i32,
    /// Its marks.
    pub marks: i32,
    /// Its angles.
    pub angles: i32,
    /// In seconds of the playlist's playing time.
    #[serde(rename = "chapterStarts", default, skip_serializing_if = "is_empty")]
    pub chapter_starts: Vec<f64>,
}

/// What libbluray says about a disc.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    /// The library's version.
    pub version: String,
    /// Its titles, by playlist number.
    pub titles: Vec<TitleInfo>,
    /// The playlist libbluray would play as the feature (its `bd_get_main_title`), or -1.
    pub main: i32,
}

/// One difference between libbluray's reading and WittyBluray's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discrepancy {
    /// -1 for the disc as a whole.
    pub playlist: i32,
    /// What differs.
    pub field: String,
    /// What WittyBluray says.
    pub pure: String,
    /// What libbluray says.
    #[serde(rename = "libbluray")]
    pub lib: String,
    /// A remark.
    #[serde(default, skip_serializing_if = "is_empty_str")]
    pub note: String,
}

impl fmt::Display for Discrepancy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = if self.playlist >= 0 { format!("playlist {:05}", self.playlist) } else { "disc".to_string() };
        write!(f, "{place} {}: WittyBluray {}, libbluray {}", self.field, self.pure, self.lib)?;
        if !self.note.is_empty() {
            write!(f, " ({})", self.note)?;
        }
        Ok(())
    }
}

/// One title record as libbluray hands it out; dropping it gives it back to the library.
pub(crate) trait TitleRec {
    fn playlist(&self) -> u32;
    /// In 90 kHz ticks.
    fn duration(&self) -> u64;
    fn clip_count(&self) -> u32;
    fn angle_count(&self) -> u8;
    fn chapter_count(&self) -> u32;
    fn mark_count(&self) -> u32;
    /// The first `n` chapters' starts, in 90 kHz ticks of playlist time. The caller has checked
    /// `n` against the chapter count and `MAX_CHAPTERS`.
    fn chapter_starts(&self, n: usize) -> Vec<u64>;
}

/// The handful of libbluray functions this module may call. The loader fills it from the shared
/// library; tests fill it with a fake.
pub(crate) trait Lib: Send + Sync {
    /// The file that was loaded.
    fn path(&self) -> String;
    /// `bd_get_version`.
    fn version(&self) -> (i32, i32, i32);
    /// `bd_init`; 0 on failure.
    fn init(&self) -> usize;
    /// `bd_open_disc`; false on failure. `keyfile` is always 0.
    fn open_disc(&self, bd: usize, device: &str, keyfile: usize) -> bool;
    /// `bd_get_titles`.
    fn get_titles(&self, bd: usize, flags: u8, min_length: u32) -> u32;
    /// `bd_get_main_title`.
    fn main_title(&self, bd: usize) -> i32;
    /// `bd_get_title_info`.
    fn title_info(&self, bd: usize, index: u32, angle: u32) -> Option<Box<dyn TitleRec + '_>>;
    /// `bd_close`.
    fn close(&self, bd: usize);
    /// Sets a variable in the C library's own environment, where libbluray looks, when that is not
    /// the one the program's `std::env` sets.
    fn setenv(&self, _name: &str, _value: &str) {}
}

struct Loaded {
    lib: Option<Arc<dyn Lib>>,
    why: String,
}

static LOADED: OnceLock<Loaded> = OnceLock::new();
/// Serialises use of the library: libbluray reads the environment when it opens a disc.
static MU: Mutex<()> = Mutex::new(());
/// Replaces the loaded library in tests.
#[cfg(test)]
pub(crate) static OVERRIDE: Mutex<Option<Arc<dyn Lib>>> = Mutex::new(None);

/// What `WITTYBLURAY_LIBBLURAY` (or an equally worded value) makes of loading.
pub(crate) fn resolve(v: &str) -> (Option<Arc<dyn Lib>>, String) {
    match v {
        "off" | "0" | "no" | "false" => (None, format!("turned off by {ENV_VAR}")),
        _ => load::load(v),
    }
}

fn current() -> (Option<Arc<dyn Lib>>, String) {
    #[cfg(test)]
    if let Some(o) = OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return (Some(o), String::new());
    }
    let l = LOADED.get_or_init(|| {
        let v = std::env::var(ENV_VAR).unwrap_or_default();
        let (lib, why) = resolve(&v);
        Loaded { lib, why }
    });
    (l.lib.clone(), l.why.clone())
}

/// Reports whether a libbluray was found and loaded.
pub fn available() -> bool {
    current().0.is_some()
}

/// Says whether a libbluray is there to ask, which one, and if not, why not.
pub fn capability() -> Cap {
    match current() {
        (Some(a), _) => Cap { available: true, version: lib_version(a.as_ref()), path: a.path(), reason: String::new() },
        (None, why) => Cap { reason: why, ..Default::default() },
    }
}

fn lib_version(a: &dyn Lib) -> String {
    let (major, minor, micro) = a.version();
    format!("{major}.{minor}.{micro}")
}

/// Says whether policy lets libbluray see the disc: its streams are clear and it has neither an
/// AACS nor a BD+ folder.
pub fn allowed(d: &Disc) -> Result<(), LibError> {
    if d.encrypted || d.aacs_folder || d.bd_plus { Err(LibError::Encrypted) } else { Ok(()) }
}

/// Asks libbluray for the disc's titles. The disc must be one that policy allows (see
/// [`allowed`]); its source must be an image file or a folder libbluray can open by path.
pub fn read(d: &Disc) -> Result<Info, LibError> {
    allowed(d)?;
    let (a, why) = current();
    let Some(a) = a else { return Err(LibError::Unavailable(why)) };
    let path = d.source.as_ref().map(|s| s.describe()).unwrap_or_default();
    if path.is_empty() {
        return Err(LibError::Failed("libbluray: the disc has no path to open".into()));
    }
    if let Err(e) = std::fs::metadata(&path) {
        return Err(LibError::Failed(format!("libbluray: the disc is not a file or folder it can open: {e}")));
    }
    let version = lib_version(a.as_ref());
    let _g = MU.lock().unwrap_or_else(|e| e.into_inner());
    read_with(a.as_ref(), &path, &version)
}

/// Closes the library's disc handle when it goes out of scope.
struct Closer<'a>(&'a dyn Lib, usize);

impl Drop for Closer<'_> {
    fn drop(&mut self) {
        self.0.close(self.1);
    }
}

/// Opens the path, lists the titles and closes it again.
pub(crate) fn read_with(a: &dyn Lib, path: &str, version: &str) -> Result<Info, LibError> {
    for k in ["LIBAACS_PATH", "LIBBDPLUS_PATH"] {
        // SAFETY: `set_var` is unsafe because another thread may read the environment as it is
        // written. This runs under `MU`, which every use of the library takes, and the program's
        // own threads do not read these two names; libbluray reads them in `bd_open_disc`, below,
        // on this thread.
        unsafe { std::env::set_var(k, NO_LIBRARY_PATH) };
        a.setenv(k, NO_LIBRARY_PATH);
    }
    let bd = a.init();
    if bd == 0 {
        return Err(LibError::Failed("libbluray: bd_init failed".into()));
    }
    let _close = Closer(a, bd);
    // No key file: nothing is decrypted.
    if !a.open_disc(bd, path, 0) {
        return Err(LibError::Failed(format!("libbluray: can't open {path}")));
    }
    let mut info = Info { version: version.to_string(), titles: Vec::new(), main: -1 };
    let n = a.get_titles(bd, 0, 0); // every title, none filtered out
    let main = a.main_title(bd);
    for i in 0..n.min(MAX_TITLES) {
        let Some(ti) = a.title_info(bd, i, 0) else { continue };
        let mut t = TitleInfo {
            playlist: ti.playlist() as i32,
            duration: ti.duration() as f64 / 90000.0,
            clips: ti.clip_count() as i32,
            chapters: ti.chapter_count() as i32,
            marks: ti.mark_count() as i32,
            angles: i32::from(ti.angle_count()),
            chapter_starts: Vec::new(),
        };
        let cc = ti.chapter_count();
        if cc > 0 && cc <= MAX_CHAPTERS {
            t.chapter_starts = ti.chapter_starts(cc as usize).into_iter().map(|s| s as f64 / 90000.0).collect();
        }
        if i64::from(i) == i64::from(main) {
            info.main = t.playlist;
        }
        drop(ti); // given back to the library before the next one is asked for
        if t.duration.is_nan() || !(0..=99999).contains(&t.playlist) {
            continue;
        }
        info.titles.push(t);
    }
    info.titles.sort_by_key(|t| t.playlist);
    Ok(info)
}

impl Info {
    /// Puts libbluray's answer in the form the ranking compares with
    /// ([`RankOptions::second_opinion`]).
    pub fn second_opinion(&self) -> SecondOpinion {
        SecondOpinion {
            source: format!("libbluray {}", self.version),
            main: self.main,
            titles: self
                .titles
                .iter()
                .map(|t| SecondOpinionTitle {
                    playlist: t.playlist,
                    duration: t.duration,
                    chapters: t.chapters,
                    angles: t.angles,
                    chapter_starts: t.chapter_starts.clone(),
                })
                .collect(),
        }
    }
}

/// Ranks the disc's playlists with libbluray's second opinion when there is one to be had, and
/// without it otherwise. The ranking's `second_opinion` says what was compared; the note says why
/// no comparison was made, when none was (and is empty otherwise).
pub fn analyze(d: &Disc, mut opt: RankOptions) -> (Ranking, String) {
    match read(d) {
        Err(e) => (d.analyze(&opt), e.to_string()),
        Ok(info) => {
            opt.second_opinion = Some(info.second_opinion());
            (d.analyze(&opt), String::new())
        }
    }
}

/// Reads the disc with libbluray and lists where it differs from WittyBluray. A disc policy does
/// not allow is refused without libbluray opening it; no library, or a failure to read, comes back
/// as a single disc-wide entry.
pub fn cross_check(d: &Disc) -> Vec<Discrepancy> {
    let one = |field: &str, pure: &str, lib: &str, note: String| {
        vec![Discrepancy { playlist: -1, field: field.into(), pure: pure.into(), lib: lib.into(), note }]
    };
    if let Err(e) = allowed(d) {
        return one("refused", "encrypted or AACS/BD+ folder", "not opened", e.to_string());
    }
    if !available() {
        return one("unavailable", "-", "-", capability().reason);
    }
    match read(d) {
        Err(e) => one("error", "-", "-", e.to_string()),
        Ok(info) => compare(d, &info),
    }
}

/// Lists where libbluray's reading differs from the disc's: the feature it would pick, playlists
/// only one of them has, and per playlist the duration (more than a second apart), the chapter
/// count and times, and the angle count.
pub fn compare(d: &Disc, info: &Info) -> Vec<Discrepancy> {
    let mut out = Vec::new();
    let r = d.analyze(&RankOptions { second_opinion: Some(info.second_opinion()), ..Default::default() });
    if let Some(so) = &r.second_opinion {
        for x in &so.disagreements {
            out.push(Discrepancy {
                playlist: x.playlist,
                field: x.field.clone(),
                pure: x.ours.clone(),
                lib: x.theirs.clone(),
                note: x.note.clone(),
            });
        }
        if so.more > 0 {
            out.push(Discrepancy {
                playlist: -1,
                field: "more".into(),
                pure: "-".into(),
                lib: "-".into(),
                note: format!("{} more differences were not listed", so.more),
            });
        }
    }
    // Playlists libbluray does not list at all, beyond the main one that the ranking already
    // reports: it drops what it finds unusable.
    let lib: BTreeSet<i32> = info.titles.iter().map(|t| t.playlist).collect();
    let missing: Vec<i32> = d.playlists.keys().copied().filter(|n| !lib.contains(n) && *n != r.main).collect();
    if !info.titles.is_empty() && !missing.is_empty() {
        let note = if missing.len() <= 8 {
            format!("[{}]", missing.iter().map(i32::to_string).collect::<Vec<_>>().join(" "))
        } else {
            format!("{} playlists", missing.len())
        };
        out.push(Discrepancy {
            playlist: -1,
            field: "present".into(),
            pure: "yes".into(),
            lib: "no".into(),
            note: format!("libbluray lists fewer playlists (it drops those it can't use): {note}"),
        });
    }
    out
}
