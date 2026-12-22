// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The engine's errors.

/// What can go wrong reading or running a disc.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A structure could not be read: its words say what and where.
    #[error("{0}")]
    Parse(String),
    /// The disc's streams are encrypted (AACS or otherwise). Nothing is ever decrypted.
    #[error("This Blu-ray is encrypted, and encrypted discs aren't supported.")]
    Encrypted,
    /// The disc isn't a Blu-ray: no BDMV, AVCHD or BDAV structure was found.
    #[error("{0}")]
    NotBluray(String),
    /// A file of the disc could not be read.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Something is wrong with one file of the disc: which file, and what.
    #[error("{path}: {what}")]
    File {
        /// The file, as the disc names it.
        path: String,
        /// What is wrong with it.
        what: String,
    },
    /// The image could not be read.
    #[error("{0}")]
    Image(#[from] witty_isofs::Error),
    /// Anything else, in words.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// A parse error with these words.
    pub fn parse(s: impl Into<String>) -> Self {
        Error::Parse(s.into())
    }

    /// Another error with these words.
    pub fn other(s: impl Into<String>) -> Self {
        Error::Other(s.into())
    }

    /// What is wrong with a file of the disc.
    pub fn file(path: impl Into<String>, what: impl Into<String>) -> Self {
        Error::File { path: path.into(), what: what.into() }
    }

    /// What went wrong, without the file it went wrong in: for a report that names what is wrong once
    /// it has said where.
    pub fn cause(&self) -> String {
        match self {
            Error::File { what, .. } => what.clone(),
            e => e.to_string(),
        }
    }
}

/// The engine's result.
pub type Result<T, E = Error> = std::result::Result<T, E>;
