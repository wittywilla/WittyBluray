// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Blu-ray engine: reads a disc's index, movie objects, playlists and clip information; runs its
//! program; reads its menus and subtitles; and works out which playlist is the film. It never
//! decrypts anything: an AACS disc is refused before anything else.

pub mod bdj;
pub mod bdjo;
pub mod bdjstatic;
pub mod bytes;
pub mod chapters;
pub mod clpi;
pub mod consistency;
pub mod diagnose;
mod episodes;
mod error;
pub mod graphics;
pub mod heuristics;
pub mod ig;
pub mod index;
#[cfg(feature = "libbluray")]
pub mod libbluray;
pub mod meta;
pub mod mobj;
pub mod mobj_static;
pub mod mpls;
pub mod nav;
pub mod open;
pub mod pg;
pub mod session;
pub mod sound;
#[cfg(any(test, feature = "synth"))]
pub mod synth;
#[cfg(test)]
mod tests;
pub mod textst;
pub mod titles;
pub mod transfer;
pub mod ts;
pub mod vm;

pub use bdjo::{BDJApp, BDJCacheItem, BDJObject, parse_bdj_object, safe_name};
pub use bdjstatic::{BDJHint, BDJHints, class_constants};
pub use chapters::Chapter;
pub use clpi::{ATCSequence, Clip, ClipStream, EPEntry, EPMap, Program, STCSequence, parse_clip};
pub use consistency::Inconsistency;
pub use error::{Error, Result};
pub use heuristics::{
    Candidate, Cluster, DEFAULT_WEIGHTS, Disagreement, Edition, Episode, Evidence, Flag, Part, ProgramReading, RankOptions, Ranking,
    SecondOpinion, SecondOpinionReport, SecondOpinionTitle, Weights, episode_name,
};
pub use index::{Index, IndexObject, ObjectKind, Title, parse_index};
pub use meta::{DiscMeta, parse_disc_meta};
pub use mobj::{Command, MovieObject, parse_movie_objects};
pub use mobj_static::{NavTarget, Reach, object_targets};
pub use mpls::{AngleClip, Extension, Mark, PlayItem, Playlist, Stream, Streams, SubPath, SubPlayItem, parse_playlist};
pub use nav::{Nav, NavOptions, Step, StepKind};
pub use open::{Disc, FileExtent, FsSource, MAX_STRUCTURE_BYTES, Source, open, open_fs, open_source};
pub use ts::{ClipReader, PACKET_SIZE};
