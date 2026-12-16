// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Blu-ray engine: reads a disc's index, movie objects, playlists and clip information; runs its
//! program; reads its menus and subtitles; and works out which playlist is the film. It never
//! decrypts anything: an AACS disc is refused before anything else.

pub mod bytes;
mod error;
pub mod graphics;
pub mod ig;
pub mod mobj;
pub mod pg;
pub mod sound;
#[cfg(test)]
mod tests;
pub mod textst;
pub mod transfer;
pub mod vm;

pub use error::{Error, Result};
pub use mobj::{Command, MovieObject, parse_movie_objects};
