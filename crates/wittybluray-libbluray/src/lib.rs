// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! libbluray, built into WittyBluray's helper program for a second opinion on a disc's titles. The
//! helper is a process of its own, so a fault in the C code takes down nothing else.
//!
//! What this build of libbluray can't do: load a decryption library, start a Java or open a disc
//! image. Those parts aren't compiled in (`vendor/README.md`, `src/without.c`).

mod native;

pub use native::Bundled;
