// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes WittyDisc's two dialog views (Disc settings, Name titles and scenes) into `views/` at the top of the
//! repository, where `witty.json`'s `views.*.root` point and `witty pack` copies them from. Only files whose contents
//! changed are rewritten; `views/` is not committed.

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../views");
    witty_disc_routes::views::write_to(&root).expect("write the dialog views");
    println!("cargo::rerun-if-changed=build.rs");
}
