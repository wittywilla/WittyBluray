// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Compiles the part of libbluray under `vendor/` that reads a folder's navigation files. See
//! `vendor/README.md` for what is left out, and `src/without.c` for what stands where it was.

use std::path::{Path, PathBuf};

const VERSION: [&str; 3] = ["1", "5", "0"];

fn main() {
    println!("cargo:rerun-if-changed=vendor");
    println!("cargo:rerun-if-changed=src/without.c");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows");
    let mac = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "macos");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc");
    let src = Path::new("vendor/libbluray/src");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));

    // What libbluray's own build makes of its version header.
    let made = std::fs::read_to_string(src.join("libbluray/bluray-version.h.in")).expect("the version header");
    let made = ["MAJOR", "MINOR", "MICRO"].iter().zip(VERSION).fold(made, |s, (k, v)| s.replace(&format!("@BLURAY_VERSION_{k}@"), v));
    std::fs::write(out.join("bluray-version.h"), made).expect("the output folder can be written");

    let mut c = cc::Build::new();
    c.warnings(false).include(&out).include(src).include(src.join("libbluray")).include(src.join("libbluray/disc"));
    if windows {
        c.define("_WIN32_WINNT", "0x0601").define("_WIN32_IE", "0x0501");
        if msvc {
            c.define("_CRT_NONSTDC_NO_WARNINGS", None).define("_CRT_SECURE_NO_WARNINGS", None);
        }
        println!("cargo:rustc-link-lib=shell32");
    } else {
        c.std("c99").define("_POSIX_C_SOURCE", "200809L");
        for have in ["HAVE_DIRENT_H", "HAVE_PTHREAD_H", "HAVE_STRINGS_H", "HAVE_SYS_TIME_H"] {
            c.define(have, "1");
        }
        c.define(if mac { "_DARWIN_C_SOURCE" } else { "_DEFAULT_SOURCE" }, None);
        c.flag_if_supported("-fvisibility=hidden");
    }
    // One system's files, by the end of their names.
    let others: &[&str] = if windows {
        &["_posix.c", "_xdg.c", "_darwin.c"]
    } else if mac {
        &["_win32.c", "_xdg.c"]
    } else {
        &["_win32.c", "_darwin.c"]
    };
    let mut files = Vec::new();
    collect(src, &mut files);
    files.retain(|f| !others.iter().any(|o| f.to_string_lossy().ends_with(o)));
    files.sort();
    c.files(files).file("src/without.c").compile("wittybluray_bluray");
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("the vendored source") {
        let p = e.expect("the vendored source").path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "c") {
            out.push(p);
        }
    }
}
