// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Big-endian fields out of a disc structure, with bounds checks. Every read past the end records
//! an error and gives zero, so a parser reads a whole structure and checks once; nothing in a
//! damaged file can make it read outside the buffer.

use std::fmt;

/// A read outside a structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfBounds {
    /// What was being read: `read` or `section`.
    pub what: &'static str,
    /// Where.
    pub off: usize,
    /// How many bytes.
    pub n: usize,
    /// The structure's length.
    pub len: usize,
}

impl fmt::Display for OutOfBounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} bytes at {} are outside the {}-byte structure", self.what, self.n, self.off, self.len)
    }
}

impl std::error::Error for OutOfBounds {}

/// Reads fields of a structure. Offsets are `i64` so a computed offset that went negative is caught
/// rather than wrapping.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rd<'a> {
    pub(crate) b: &'a [u8],
    pub(crate) err: Option<OutOfBounds>,
}

fn to_usize(v: i64) -> usize {
    usize::try_from(v.max(0)).unwrap_or(usize::MAX)
}

impl<'a> Rd<'a> {
    /// A reader over `b`.
    pub(crate) fn new(b: &'a [u8]) -> Self {
        Self { b, err: None }
    }

    /// The structure's length.
    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.b.len()
    }

    /// Whether a read went outside the structure.
    pub(crate) fn failed(&self) -> bool {
        self.err.is_some()
    }

    fn fail(&mut self, what: &'static str, off: i64, n: i64) {
        if self.err.is_none() {
            self.err = Some(OutOfBounds { what, off: to_usize(off), n: to_usize(n), len: self.b.len() });
        }
    }

    fn range(len: usize, off: i64, n: i64) -> Option<(usize, usize)> {
        // off+n is never formed before the check, so nothing wraps.
        let (o, c) = (usize::try_from(off).ok()?, usize::try_from(n).ok()?);
        (o <= len && c <= len - o).then_some((o, c))
    }

    fn ok(&mut self, off: i64, n: i64) -> Option<usize> {
        match Self::range(self.b.len(), off, n) {
            Some((o, _)) => Some(o),
            None => {
                self.fail("read", off, n);
                None
            }
        }
    }

    /// Whether `n` bytes at `off` lie inside the structure. A miss is recorded like any failed read.
    pub(crate) fn fits(&mut self, off: i64, n: i64) -> bool {
        self.ok(off, n).is_some()
    }

    /// One byte.
    pub(crate) fn u8(&mut self, off: i64) -> u8 {
        self.ok(off, 1).map_or(0, |o| self.b[o])
    }

    /// Two bytes, big-endian.
    pub(crate) fn u16(&mut self, off: i64) -> u16 {
        self.ok(off, 2).map_or(0, |o| u16::from_be_bytes([self.b[o], self.b[o + 1]]))
    }

    /// Four bytes, big-endian.
    pub(crate) fn u32(&mut self, off: i64) -> u32 {
        self.ok(off, 4).map_or(0, |o| u32::from_be_bytes(self.b[o..o + 4].try_into().unwrap_or([0; 4])))
    }

    /// Eight bytes, big-endian.
    pub(crate) fn u64(&mut self, off: i64) -> u64 {
        self.ok(off, 8).map_or(0, |o| u64::from_be_bytes(self.b[o..o + 8].try_into().unwrap_or([0; 8])))
    }

    /// `n` bytes as text with trailing NULs removed. Bytes that aren't UTF-8 are replaced.
    pub(crate) fn str(&mut self, off: i64, n: i64) -> String {
        match self.ok(off, n) {
            Some(o) => {
                let mut s = &self.b[o..o + to_usize(n)];
                while let [rest @ .., 0] = s {
                    s = rest;
                }
                String::from_utf8_lossy(s).into_owned()
            }
            None => String::new(),
        }
    }

    /// `n` raw bytes, or an empty slice when they are outside.
    #[allow(dead_code)]
    pub(crate) fn bytes(&mut self, off: i64, n: i64) -> &'a [u8] {
        match self.ok(off, n) {
            Some(o) => &self.b[o..o + to_usize(n)],
            None => &[],
        }
    }

    /// A reader of its own over `n` bytes at `off`, so a damaged part of a file (a stream table,
    /// an entry-point map) fails by itself and leaves the rest readable. A range outside the
    /// structure gives an empty reader that has already failed.
    pub(crate) fn at(&self, off: i64, n: i64) -> Rd<'a> {
        match Self::range(self.b.len(), off, n) {
            Some((o, c)) => Rd::new(&self.b[o..o + c]),
            None => {
                let mut s = Rd::new(&[]);
                s.fail("section", off, n);
                s
            }
        }
    }

    /// `at` to the end of the structure.
    pub(crate) fn rest(&self, off: i64) -> Rd<'a> {
        match usize::try_from(off).ok().filter(|&o| o <= self.b.len()) {
            Some(o) => Rd::new(&self.b[o..]),
            None => {
                let mut s = Rd::new(&[]);
                s.fail("section", off, 0);
                s
            }
        }
    }

    /// The error, if a read failed, as a result.
    pub(crate) fn check(&self) -> Result<(), OutOfBounds> {
        self.err.clone().map_or(Ok(()), Err)
    }
}

/// A 45 kHz timestamp in seconds.
pub fn ticks45(t: u32) -> f64 {
    f64::from(t) / 45000.0
}
