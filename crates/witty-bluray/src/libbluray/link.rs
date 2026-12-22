// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module's main process and its `libbluray` process say to each other: one question and one answer, as
//! JSON text, at most 1 MB. `{"t":"capability"}` is answered with `{"t":"cap", ...}` and
//! `{"t":"read","dir":"<session>"}` with `{"t":"info", ...}`; either may be `{"t":"failed","why":"..."}`.

use serde::{Deserialize, Serialize};

use super::{Cap, Info};

/// The route both processes speak over.
pub const LINK_OPERATION: &str = "libblurayLink";
/// Where the main process puts a disc's navigation files for the other, in the data folder.
pub const FOLDER: &str = "libbluray";
/// The most a message may hold, as the host allows.
const MAX_MESSAGE: usize = 1 << 20;

/// What the main process asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Ask {
    /// Which libbluray is there to ask.
    Capability,
    /// Its reading of the disc whose navigation files are in `data/libbluray/<dir>`.
    Read {
        /// The session's folder.
        dir: String,
    },
}

/// What the process answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Said {
    /// The libbluray there is.
    Cap(Cap),
    /// What it read.
    Info(Info),
    /// Why not.
    Failed {
        /// In words.
        why: String,
    },
}

impl Said {
    /// A failure, in words.
    pub fn failed(why: impl Into<String>) -> Self {
        Self::Failed { why: why.into() }
    }
}

/// Whether a session's folder name is one the main process makes: a disc can't name a path.
pub fn valid_name(dir: &str) -> bool {
    !dir.is_empty() && dir.len() <= 64 && dir.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// An answer as one message: a disc with so many titles that their chapters' times make it too large is
/// told without the times, and one that is too large even so is a failure, said.
pub fn fit(mut said: Said) -> String {
    loop {
        let t = serde_json::to_string(&said).unwrap_or_default();
        if t.len() <= MAX_MESSAGE {
            return t;
        }
        if let Said::Info(i) = &mut said
            && i.titles.iter().any(|t| !t.chapter_starts.is_empty())
        {
            i.titles.iter_mut().for_each(|t| t.chapter_starts.clear());
        } else {
            said = Said::failed("libbluray's answer was too large to pass on");
        }
    }
}
