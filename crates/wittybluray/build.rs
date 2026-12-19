// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes WittyDisc's two dialog views (Disc settings, Name titles and scenes) into `views/` at the top of the
//! repository, where `witty.json`'s `views.*.root` point and `witty pack` copies them from. Only files whose contents
//! changed are rewritten; `views/` is not committed.

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../views");
    witty_disc_routes::views::write_to(&root).expect("write the dialog views");
    // The contract of the shared feature disc.playback, where witty.json's `provides` says it is.
    witty_disc_routes::playback::write_contract(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("write the disc.playback contract");
    println!("cargo::rerun-if-changed=build.rs");
}
