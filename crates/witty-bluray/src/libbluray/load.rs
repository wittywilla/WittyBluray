// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The loader: loads the libbluray shared library at the full path it is given and binds the eight
//! functions this module calls. Nothing else of the library is reachable from here, and nothing is
//! searched for.
//!
//! Every `unsafe` block below is one of three kinds: loading a library (whose initialisers run),
//! looking a symbol up and giving it the C signature libbluray's public header declares, and
//! calling it or reading the records it hands back. The library is kept loaded for as long as its
//! function pointers can be called (they live in the same struct), and the record layouts are the
//! leading fields of `BLURAY_TITLE_INFO` and `BLURAY_TITLE_CHAPTER` as the public header declares
//! them, laid out by `repr(C)` as a C compiler does.

use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::Arc;

use libloading::Library;

use super::{Lib, MAX_CHAPTERS, TitleRec};

/// The leading fields of `BLURAY_TITLE_INFO`. Only these are read.
#[repr(C)]
struct CTitleInfo {
    idx: u32,
    playlist: u32,
    /// 90 kHz.
    duration: u64,
    clip_count: u32,
    angle_count: u8,
    chapter_count: u32,
    mark_count: u32,
    clips: *const c_void,
    chapters: *const CChapter,
    marks: *const c_void,
}

/// The leading fields of `BLURAY_TITLE_CHAPTER`.
#[repr(C)]
struct CChapter {
    idx: u32,
    /// 90 kHz, playlist time.
    start: u64,
    duration: u64,
    offset: u64,
    clip_ref: u32,
}

/// `BLURAY_TITLE_CHAPTER` from libbluray 1.5.0 on: the same fields and the chapter's name after them, so
/// the records are longer and the array has to be walked with this layout.
#[repr(C)]
struct CChapterNamed {
    chapter: CChapter,
    name: *const c_char,
}

/// Whether a libbluray of this version lays its chapters out as [`CChapterNamed`].
pub(super) fn names_chapters(version: (i32, i32, i32)) -> bool {
    version >= (1, 5, 0)
}

type VersionFn = unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int);
type InitFn = unsafe extern "C" fn() -> *mut c_void;
type OpenFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type TitlesFn = unsafe extern "C" fn(*mut c_void, u8, u32) -> u32;
type MainFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type InfoFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> *mut CTitleInfo;
type FreeFn = unsafe extern "C" fn(*mut CTitleInfo);
type CloseFn = unsafe extern "C" fn(*mut c_void);

/// A loaded libbluray.
struct Real {
    path: String,
    version: VersionFn,
    init: InitFn,
    open: OpenFn,
    titles: TitlesFn,
    main: MainFn,
    info: InfoFn,
    free: FreeFn,
    close: CloseFn,
    /// The library's chapter records carry a name (1.5.0 and later): see [`CChapterNamed`].
    named: bool,
    /// The C runtime's `_putenv_s`, where libbluray's environment is not the program's.
    #[cfg(windows)]
    putenv: Option<(Library, unsafe extern "C" fn(*const c_char, *const c_char) -> c_int)>,
    /// Keeps the library loaded while the pointers above are in use.
    _lib: Library,
}

/// One title record; given back to the library on drop.
struct Rec<'a> {
    p: *mut CTitleInfo,
    owner: &'a Real,
}

impl Rec<'_> {
    fn t(&self) -> &CTitleInfo {
        // SAFETY: `p` is non-null (checked in `title_info`) and points at a record the library
        // keeps valid until `bd_free_title_info`, which only `drop` calls.
        unsafe { &*self.p }
    }
}

impl TitleRec for Rec<'_> {
    fn playlist(&self) -> u32 {
        self.t().playlist
    }
    fn duration(&self) -> u64 {
        self.t().duration
    }
    fn clip_count(&self) -> u32 {
        self.t().clip_count
    }
    fn angle_count(&self) -> u8 {
        self.t().angle_count
    }
    fn chapter_count(&self) -> u32 {
        self.t().chapter_count
    }
    fn mark_count(&self) -> u32 {
        self.t().mark_count
    }
    fn chapter_starts(&self, n: usize) -> Vec<u64> {
        let t = self.t();
        if t.chapters.is_null() || n == 0 || n > MAX_CHAPTERS as usize || n > t.chapter_count as usize {
            return Vec::new();
        }
        // SAFETY: the library says `chapters` holds `chapter_count` records of the layout its version
        // uses, `n` is no more than that and no more than `MAX_CHAPTERS`, and the array is the
        // library's until the title is freed; the values are copied out here, before then.
        if self.owner.named {
            let named = t.chapters.cast::<CChapterNamed>();
            unsafe { std::slice::from_raw_parts(named, n) }.iter().map(|c| c.chapter.start).collect()
        } else {
            unsafe { std::slice::from_raw_parts(t.chapters, n) }.iter().map(|c| c.start).collect()
        }
    }
}

impl Drop for Rec<'_> {
    fn drop(&mut self) {
        // SAFETY: `p` came from `bd_get_title_info` and is freed exactly once, here.
        unsafe { (self.owner.free)(self.p) }
    }
}

impl Lib for Real {
    fn path(&self) -> String {
        self.path.clone()
    }

    fn version(&self) -> (i32, i32, i32) {
        let (mut a, mut b, mut c) = (0, 0, 0);
        // SAFETY: three valid, writable ints.
        unsafe { (self.version)(&mut a, &mut b, &mut c) };
        (a, b, c)
    }

    fn init(&self) -> usize {
        // SAFETY: `bd_init` takes nothing; a null result is a failure.
        unsafe { (self.init)() as usize }
    }

    fn open_disc(&self, bd: usize, device: &str, keyfile: usize) -> bool {
        let Ok(path) = CString::new(device) else { return false };
        // No key file is ever passed: `keyfile` is always 0, and only 0 is accepted here.
        if keyfile != 0 {
            return false;
        }
        // SAFETY: `bd` came from `bd_init` and is not closed yet; `path` is a NUL-terminated
        // string that outlives the call, and the key file is a null pointer.
        unsafe { (self.open)(bd as *mut c_void, path.as_ptr(), std::ptr::null()) != 0 }
    }

    fn get_titles(&self, bd: usize, flags: u8, min_length: u32) -> u32 {
        // SAFETY: `bd` is an open handle from `bd_init`.
        unsafe { (self.titles)(bd as *mut c_void, flags, min_length) }
    }

    fn main_title(&self, bd: usize) -> i32 {
        // SAFETY: `bd` is an open handle from `bd_init`.
        unsafe { (self.main)(bd as *mut c_void) }
    }

    fn title_info(&self, bd: usize, index: u32, angle: u32) -> Option<Box<dyn TitleRec + '_>> {
        // SAFETY: `bd` is an open handle; the library returns null for a title it can't read.
        let p = unsafe { (self.info)(bd as *mut c_void, index, angle) };
        if p.is_null() { None } else { Some(Box::new(Rec { p, owner: self })) }
    }

    fn close(&self, bd: usize) {
        // SAFETY: `bd` came from `bd_init` and is closed once, by the guard in `read_with`.
        unsafe { (self.close)(bd as *mut c_void) }
    }

    #[cfg(windows)]
    fn setenv(&self, name: &str, value: &str) {
        let (Some((_, put)), Ok(n), Ok(v)) = (&self.putenv, CString::new(name), CString::new(value)) else { return };
        // SAFETY: two NUL-terminated strings that outlive the call; `_putenv_s` copies them.
        unsafe { put(n.as_ptr(), v.as_ptr()) };
    }
}

/// Loads a library by its full path.
#[cfg(unix)]
fn open_library(name: &str) -> Result<Library, libloading::Error> {
    use libloading::os::unix::{Library as Unix, RTLD_LOCAL, RTLD_NOW};
    // SAFETY: loading a library runs its initialisers; that is what the user asked for by
    // installing libbluray and letting the module use it, or naming the file.
    unsafe { Unix::open(Some(name), RTLD_NOW | RTLD_LOCAL) }.map(Library::from)
}

/// Loads a library named by a full path from that path, and one named without (only the C
/// runtime, here) from the system folder only, never from the current folder or the search path:
/// a disc folder must not be able to supply a library. The libraries libbluray itself needs are
/// found beside it or in the system folder.
#[cfg(windows)]
fn open_library(name: &str) -> Result<Library, libloading::Error> {
    use libloading::os::windows::Library as Win;
    const SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const SEARCH_SYSTEM32: u32 = 0x0000_0800;
    let flags = if std::path::Path::new(name).is_absolute() { SEARCH_DLL_LOAD_DIR | SEARCH_SYSTEM32 } else { SEARCH_SYSTEM32 };
    // SAFETY: as for the other platforms: loading runs the library's initialisers.
    unsafe { Win::load_with_flags(name, flags) }.map(Library::from)
}

/// Looks a function up by its C name (NUL-terminated).
///
/// # Safety
/// `T` must be the function pointer type of the C signature the library declares for `name`.
unsafe fn sym<T: Copy>(lib: &Library, name: &'static str) -> Result<T, String> {
    // SAFETY: the caller promises `T` fits; the pointer is copied out and only used while the
    // library is kept in the same struct.
    unsafe { lib.get::<T>(name.as_bytes()).map(|s| *s) }
        .map_err(|_| format!("not a usable libbluray: {} is missing", name.trim_end_matches('\0')))
}

fn bind(path: &str, lib: Library) -> Result<Real, String> {
    // SAFETY: each type is the signature libbluray's public header declares for that function.
    let mut real = unsafe {
        Real {
            path: path.to_string(),
            version: sym(&lib, "bd_get_version\0")?,
            init: sym(&lib, "bd_init\0")?,
            open: sym(&lib, "bd_open_disc\0")?,
            titles: sym(&lib, "bd_get_titles\0")?,
            main: sym(&lib, "bd_get_main_title\0")?,
            info: sym(&lib, "bd_get_title_info\0")?,
            free: sym(&lib, "bd_free_title_info\0")?,
            close: sym(&lib, "bd_close\0")?,
            named: false,
            #[cfg(windows)]
            putenv: c_putenv(),
            _lib: lib,
        }
    };
    real.named = names_chapters(real.version());
    Ok(real)
}

/// The universal C runtime's `_putenv_s`, when it can be had: libbluray reads its environment, not
/// the one the program's own runtime keeps.
#[cfg(windows)]
fn c_putenv() -> Option<(Library, unsafe extern "C" fn(*const c_char, *const c_char) -> c_int)> {
    let ucrt = open_library("ucrtbase.dll").ok()?;
    // SAFETY: `_putenv_s(const char *name, const char *value)` is the CRT's declaration.
    let f = unsafe { sym::<unsafe extern "C" fn(*const c_char, *const c_char) -> c_int>(&ucrt, "_putenv_s\0") }.ok()?;
    Some((ucrt, f))
}

/// Loads and binds the libbluray at `path`, a full path. The error is what to tell a person when
/// it can't be used.
pub(super) fn load(path: &str) -> Result<Arc<dyn Lib>, String> {
    if path.is_empty() || !std::path::Path::new(path).is_absolute() {
        return Err(format!("{path:?} is not the full path of a library"));
    }
    // The system's own account of why it couldn't load the file runs to a paragraph; the name is
    // what a person needs.
    let lib = open_library(path).map_err(|_| format!("{path} could not be loaded"))?;
    match bind(path, lib) {
        Ok(r) => Ok(Arc::new(r)),
        Err(e) => Err(format!("{path}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// libbluray 1.5.0 added a name to each chapter record: read with the old layout, a newer library's
    /// chapters come out at the wrong places (every start after the first is another field).
    #[test]
    fn chapter_records_follow_the_library_version() {
        assert!(!names_chapters((1, 3, 4)) && !names_chapters((1, 4, 9)));
        assert!(names_chapters((1, 5, 0)) && names_chapters((1, 5, 2)) && names_chapters((2, 0, 0)));
        let pointer = std::mem::size_of::<*const c_char>();
        assert_eq!(std::mem::size_of::<CChapterNamed>(), std::mem::size_of::<CChapter>() + pointer);
        assert_eq!(std::mem::offset_of!(CChapterNamed, chapter), 0, "the old fields come first");
    }
}
