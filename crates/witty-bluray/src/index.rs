// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! index.bdmv: what the disc does when inserted (first play), what its top menu is, and the list
//! of titles. Each points at an HDMV movie object (a small program of navigation commands) or a
//! BD-J object (a Java program, which runs in a separate process when the server has Java).

use crate::bytes::Rd;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

/// What kind of program an index entry runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
#[repr(u8)]
pub enum ObjectKind {
    /// Nothing.
    #[default]
    None = 0,
    /// A movie object in MovieObject.bdmv.
    Hdmv = 1,
    /// A BD-J (Java) object.
    Bdj = 2,
}

impl From<u8> for ObjectKind {
    fn from(v: u8) -> Self {
        match v {
            1 => ObjectKind::Hdmv,
            2 => ObjectKind::Bdj,
            _ => ObjectKind::None,
        }
    }
}

impl From<ObjectKind> for u8 {
    fn from(k: ObjectKind) -> u8 {
        k as u8
    }
}

impl std::fmt::Display for ObjectKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ObjectKind::Hdmv => "HDMV",
            ObjectKind::Bdj => "BD-J",
            ObjectKind::None => "none",
        })
    }
}

/// One entry of the index: first play, top menu or a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct IndexObject {
    /// What it runs.
    pub kind: ObjectKind,
    /// The object has a menu (an IG stream or BD-J UI) rather than just playing.
    pub interactive: bool,
    /// HDMV: the movie object to run.
    pub movie_object: usize,
    /// BD-J: the object's name (BDMV/BDJO/<name>.bdjo).
    #[serde(rename = "BDJName")]
    pub bdj_name: String,
}

/// A disc title as the player's title list shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Title {
    /// 1-based, as JUMP_TITLE names them.
    pub number: i32,
    /// What the user may do while this title plays: 0 = anything, 1 = no title search, 2 = no
    /// title search and no menu call.
    pub access: i32,
    /// What it runs.
    pub object: IndexObject,
}

/// BDMV/index.bdmv.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Index {
    /// The format version, e.g. `0200`.
    pub version: String,
    /// The disc prefers 3D output when the player can.
    #[serde(rename = "Stereo3D")]
    pub stereo3d: bool,
    /// The disc says it holds 3D content.
    pub has_content: bool,
    /// The initial dynamic range of an Ultra HD disc.
    pub dynamic_range: i32,
    /// The disc's main video, as its menus expect: 1 = 480i, 2 = 576i, 3 = 480p, 4 = 1080i, 5 =
    /// 720p, 6 = 1080p, 7 = 576p.
    pub video_format: i32,
    /// Frame rate: 1 = 23.976, 2 = 24, 3 = 25, 4 = 29.97, 6 = 50, 7 = 59.94.
    pub frame_rate: i32,
    /// What the disc runs when inserted.
    pub first_play: IndexObject,
    /// What the menu key runs.
    pub top_menu: IndexObject,
    /// The titles.
    pub titles: Vec<Title>,
}

/// Parses index.bdmv.
pub fn parse_index(b: &[u8]) -> Result<Index> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "INDX" {
        return Err(Error::parse("index.bdmv: not an index file"));
    }
    let mut ix = Index { version: r.str(4, 4), ..Default::default() };
    let start = i64::from(r.u32(8));
    // AppInfoBDMV
    let flags = r.u8(44);
    ix.stereo3d = flags & 0x40 != 0;
    ix.has_content = flags & 0x20 != 0;
    ix.dynamic_range = i32::from(flags & 15);
    ix.video_format = i32::from(r.u8(45) >> 4);
    ix.frame_rate = i32::from(r.u8(45) & 15);
    // Indexes
    let mut o = start + 4;
    ix.first_play = index_object(&mut r, o);
    o += 12; // every entry has the same size
    ix.top_menu = index_object(&mut r, o);
    o += 12;
    let n = usize::from(r.u16(o));
    o += 2;
    if n > 1000 {
        return Err(Error::file("index.bdmv", format!("{n} titles is more than a disc can have")));
    }
    let mut i = 0;
    while i < n && !r.failed() {
        let access = i32::from((r.u8(o) >> 4) & 3);
        let object = index_object(&mut r, o);
        o += 12;
        ix.titles.push(Title { number: i32::try_from(i + 1).unwrap_or(i32::MAX), access, object });
        i += 1;
    }
    r.check().map_err(|e| Error::file("index.bdmv", e.to_string()))?;
    Ok(ix)
}

fn index_object(r: &mut Rd<'_>, o: i64) -> IndexObject {
    let kind = ObjectKind::from(r.u8(o) >> 6);
    match kind {
        ObjectKind::Hdmv => {
            IndexObject { kind, interactive: r.u8(o + 4) >> 6 == 1, movie_object: usize::from(r.u16(o + 6)), ..Default::default() }
        }
        ObjectKind::Bdj => IndexObject { kind, interactive: r.u8(o + 4) >> 6 == 3, bdj_name: r.str(o + 6, 5), ..Default::default() },
        ObjectKind::None => IndexObject::default(),
    }
}
