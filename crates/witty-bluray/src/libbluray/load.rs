// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The loader: finds a libbluray shared library the user has installed and binds the eight
//! functions this module calls. Nothing else of the library is reachable from here.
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
        // SAFETY: the library says `chapters` holds `chapter_count` records, `n` is no more than
        // that and no more than `MAX_CHAPTERS`, and the array is the library's until the title is
        // freed; the values are copied out here, before then.
        unsafe { std::slice::from_raw_parts(t.chapters, n) }.iter().map(|c| c.start).collect()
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

/// The names to try when none is given.
#[cfg(target_os = "macos")]
fn library_names() -> Vec<String> {
    // The loader's own search, then where Homebrew and MacPorts install.
    // The 1.5 series is version 4 of the library (as Homebrew installs it).
    let mut v = Vec::new();
    for n in ["libbluray.2.dylib", "libbluray.4.dylib"] {
        v.push(n.to_string());
        for dir in ["/opt/homebrew/lib", "/usr/local/lib", "/opt/local/lib"] {
            v.push(format!("{dir}/{n}"));
        }
    }
    v.push("libbluray.dylib".into());
    v
}

#[cfg(windows)]
fn library_names() -> Vec<String> {
    ["libbluray-2.dll", "libbluray.dll", "bluray.dll"].map(String::from).to_vec()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn library_names() -> Vec<String> {
    ["libbluray.so.2", "libbluray.so.4", "libbluray.so"].map(String::from).to_vec()
}

/// Loads a library by name.
#[cfg(unix)]
fn open_library(name: &str) -> Result<Library, libloading::Error> {
    use libloading::os::unix::{Library as Unix, RTLD_LOCAL, RTLD_NOW};
    // SAFETY: loading a library runs its initialisers; that is what the user asked for by
    // installing libbluray or naming the file in the environment.
    unsafe { Unix::open(Some(name), RTLD_NOW | RTLD_LOCAL) }.map(Library::from)
}

/// Loads a library named by a full path from that path, and one named without from the system
/// folder or the program's own folder only, never from the current folder or the search path: a
/// disc folder must not be able to supply a library.
#[cfg(windows)]
fn open_library(name: &str) -> Result<Library, libloading::Error> {
    use libloading::os::windows::Library as Win;
    const SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const SEARCH_APPLICATION_DIR: u32 = 0x0000_0200;
    const SEARCH_SYSTEM32: u32 = 0x0000_0800;
    let flags = if std::path::Path::new(name).is_absolute() {
        SEARCH_DLL_LOAD_DIR | SEARCH_SYSTEM32
    } else {
        SEARCH_APPLICATION_DIR | SEARCH_SYSTEM32
    };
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
    unsafe {
        Ok(Real {
            path: path.to_string(),
            version: sym(&lib, "bd_get_version\0")?,
            init: sym(&lib, "bd_init\0")?,
            open: sym(&lib, "bd_open_disc\0")?,
            titles: sym(&lib, "bd_get_titles\0")?,
            main: sym(&lib, "bd_get_main_title\0")?,
            info: sym(&lib, "bd_get_title_info\0")?,
            free: sym(&lib, "bd_free_title_info\0")?,
            close: sym(&lib, "bd_close\0")?,
            #[cfg(windows)]
            putenv: c_putenv(),
            _lib: lib,
        })
    }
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

/// Finds and binds a libbluray: the one file `only` names when it is not empty, else the usual
/// names. The reason is what to tell a person when none could be used.
pub(super) fn load(only: &str) -> (Option<Arc<dyn Lib>>, String) {
    let names = if only.is_empty() { library_names() } else { vec![only.to_string()] };
    let mut errs: Vec<String> = Vec::new();
    for n in &names {
        let lib = match open_library(n) {
            Ok(l) => l,
            Err(_) => {
                // The system's own account of where it looked runs to a paragraph; the name is
                // what a person needs.
                errs.push(format!("{n} could not be loaded"));
                continue;
            }
        };
        match bind(n, lib) {
            Ok(r) => return (Some(Arc::new(r)), String::new()),
            Err(e) => errs.push(format!("{n}: {e}")),
        }
    }
    if errs.len() > 3 {
        errs.truncate(3);
        errs.push("...".into());
    }
    (None, format!("no usable libbluray was found on this machine ({})", errs.join("; ")))
}
