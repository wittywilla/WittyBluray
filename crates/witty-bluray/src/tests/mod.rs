// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The engine's tests, one module per part.

mod attack;
mod bdj;
mod bluray;
mod confine;
mod crosscheck;
mod diagnose;
mod doors;
mod export_synth;
mod fuzz;
mod heuristics;
mod hostile;
mod lead;
#[cfg(feature = "libbluray")]
mod libbluray;
mod limits;
mod link;
mod nonetwork;
mod platform;
mod player;
mod property;
mod quirks;
mod retail;
mod robust;
mod scenarios;
mod session;
mod subtitles;
mod transfer;
mod udf;
mod zip64;

pub(crate) use bdj::testdata;

/// A playlist number in a test's message: the number as asked (`{:05}` pads it), or `none`.
pub(crate) struct Pl(pub Option<i32>);

impl std::fmt::Display for Pl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(n) => std::fmt::Display::fmt(&n, f),
            None => f.write_str("none"),
        }
    }
}
