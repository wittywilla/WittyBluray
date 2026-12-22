// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! MovieObject.bdmv: the disc's HDMV programs. A movie object is a list of navigation commands the
//! player runs when the index or a JUMP/CALL names it; its commands start playlists, branch,
//! compare and set registers. The commands themselves are decoded and run in `vm`.

use crate::Error;
use crate::bytes::Rd;

/// One 12-byte HDMV navigation command, as stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Command {
    /// The operation word.
    pub op: u32,
    /// The destination operand.
    pub dst: u32,
    /// The source operand.
    pub src: u32,
}

/// One program.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MovieObject {
    /// Playback resumes in this object after a menu call.
    pub resume_intention: bool,
    /// The viewer's menu key is ignored while it runs.
    pub menu_call_mask: bool,
    /// The viewer's title search is ignored while it runs.
    pub title_search_mask: bool,
    /// Its commands.
    pub commands: Vec<Command>,
}

/// Parses MovieObject.bdmv.
pub fn parse_movie_objects(b: &[u8]) -> Result<Vec<MovieObject>, Error> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "MOBJ" {
        return Err(Error::parse("MovieObject.bdmv: not a movie object file"));
    }
    let mut o: i64 = 40;
    let n = usize::from(r.u16(o + 8));
    o += 10;
    if n > 10000 {
        return Err(Error::file("MovieObject.bdmv", format!("{n} objects is more than a disc can have")));
    }
    let mut out = Vec::with_capacity(n.min(b.len() / 4));
    let mut i = 0;
    while i < n && !r.failed() {
        let flags = r.u16(o);
        let nc = usize::from(r.u16(o + 2));
        o += 4;
        if nc > 100_000 {
            return Err(Error::file("MovieObject.bdmv", format!("object {i} has {nc} commands")));
        }
        // The count is the file's word for it: room is only made for the commands the file is long
        // enough to hold.
        let room = usize::try_from(o).ok().filter(|&x| x <= b.len()).map_or(0, |x| nc.min((b.len() - x) / 12));
        let mut m = MovieObject {
            resume_intention: flags & 0x8000 != 0,
            menu_call_mask: flags & 0x4000 != 0,
            title_search_mask: flags & 0x2000 != 0,
            commands: Vec::with_capacity(room),
        };
        let mut c = 0;
        while c < nc && !r.failed() {
            m.commands.push(Command { op: r.u32(o), dst: r.u32(o + 4), src: r.u32(o + 8) });
            o += 12;
            c += 1;
        }
        out.push(m);
        i += 1;
    }
    r.check().map_err(|e| Error::file("MovieObject.bdmv", e.to_string()))?;
    Ok(out)
}
