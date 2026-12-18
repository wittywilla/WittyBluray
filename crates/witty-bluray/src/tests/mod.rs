// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The ported tests, one module per Go test file.

mod attack;
mod bdj;
mod bluray;
#[cfg(target_os = "linux")]
mod confine;
mod crosscheck;
mod diagnose;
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
