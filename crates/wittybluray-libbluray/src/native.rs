// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The eight functions of libbluray this program calls, and the records it reads of their answers.
//! `bd_read` and the other calls that read a stream aren't declared, so nothing here can call them.
//!
//! Every `unsafe` block is a call of one of them, or reads a record the library handed back. The
//! layouts are the public header's (`vendor/libbluray/src/libbluray/bluray.h`), which this very
//! library was compiled from.
#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int, c_void};

use witty_bluray::libbluray::{Lib, MAX_CHAPTERS, TitleRec};

/// `BLURAY_TITLE_INFO`, without the two flags at its end, which nothing here reads.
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

/// `BLURAY_TITLE_CHAPTER`.
#[repr(C)]
struct CChapter {
    idx: u32,
    /// 90 kHz, playlist time.
    start: u64,
    duration: u64,
    offset: u64,
    clip_ref: u32,
    name: *const c_char,
}

unsafe extern "C" {
    fn bd_get_version(major: *mut c_int, minor: *mut c_int, micro: *mut c_int);
    fn bd_init() -> *mut c_void;
    fn bd_open_disc(bd: *mut c_void, path: *const c_char, keyfile: *const c_char) -> c_int;
    fn bd_get_titles(bd: *mut c_void, flags: u8, min_length: u32) -> u32;
    fn bd_get_main_title(bd: *mut c_void) -> c_int;
    fn bd_get_title_info(bd: *mut c_void, index: u32, angle: u32) -> *mut CTitleInfo;
    fn bd_free_title_info(info: *mut CTitleInfo);
    fn bd_close(bd: *mut c_void);
}

/// The libbluray built into this program.
pub struct Bundled;

/// One title record; given back to the library on drop.
struct Rec(*mut CTitleInfo);

impl Rec {
    fn t(&self) -> &CTitleInfo {
        // SAFETY: the pointer isn't null (checked in `title_info`), and the library keeps the
        // record until `bd_free_title_info`, which only `drop` calls.
        unsafe { &*self.0 }
    }
}

impl TitleRec for Rec {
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
        // SAFETY: `chapters` holds `chapter_count` records, `n` is no more than that, and they are
        // the library's until the title is freed; the values are copied out here, before then.
        unsafe { std::slice::from_raw_parts(t.chapters, n) }.iter().map(|c| c.start).collect()
    }
}

impl Drop for Rec {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `bd_get_title_info` and is freed once, here.
        unsafe { bd_free_title_info(self.0) }
    }
}

impl Lib for Bundled {
    fn version(&self) -> (i32, i32, i32) {
        let (mut a, mut b, mut c) = (0, 0, 0);
        // SAFETY: three valid, writable ints.
        unsafe { bd_get_version(&mut a, &mut b, &mut c) };
        (a, b, c)
    }

    fn init(&self) -> usize {
        // SAFETY: `bd_init` takes nothing; a null result is a failure.
        unsafe { bd_init() as usize }
    }

    fn open_disc(&self, bd: usize, device: &str, keyfile: usize) -> bool {
        let Ok(path) = CString::new(device) else { return false };
        // No key file is ever passed: only 0 is accepted here.
        if keyfile != 0 {
            return false;
        }
        // SAFETY: `bd` came from `bd_init` and isn't closed yet; `path` ends in NUL and outlives
        // the call, and the key file is a null pointer.
        unsafe { bd_open_disc(bd as *mut c_void, path.as_ptr(), std::ptr::null()) != 0 }
    }

    fn get_titles(&self, bd: usize, flags: u8, min_length: u32) -> u32 {
        // SAFETY: `bd` is an open handle from `bd_init`.
        unsafe { bd_get_titles(bd as *mut c_void, flags, min_length) }
    }

    fn main_title(&self, bd: usize) -> i32 {
        // SAFETY: `bd` is an open handle from `bd_init`.
        unsafe { bd_get_main_title(bd as *mut c_void) }
    }

    fn title_info(&self, bd: usize, index: u32, angle: u32) -> Option<Box<dyn TitleRec + '_>> {
        // SAFETY: `bd` is an open handle; the library answers null for a title it can't read.
        let p = unsafe { bd_get_title_info(bd as *mut c_void, index, angle) };
        if p.is_null() { None } else { Some(Box::new(Rec(p))) }
    }

    fn close(&self, bd: usize) {
        // SAFETY: `bd` came from `bd_init` and is closed once, by the guard round every reading.
        unsafe { bd_close(bd as *mut c_void) }
    }
}
