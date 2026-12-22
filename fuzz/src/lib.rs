// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the targets share: structure files with their mark put right, a graphics stream handed
//! to a parser a display set at a time, and a disc held in memory.

use std::{collections::BTreeSet, sync::Arc};

use witty_bluray::{Error, FileExtent, Result, Source};
use witty_isofs::Image;

/// The input as a structure file: an even first byte of it has the four-letter mark put right.
pub fn marked(data: &[u8], mark: &[u8; 4]) -> Vec<u8> {
    let Some((&form, rest)) = data.split_first() else {
        return Vec::new();
    };
    let mut b = rest.to_vec();
    if form % 2 == 0 && b.len() >= 4 {
        b[..4].copy_from_slice(mark);
    }
    b
}

/// Hands a graphics stream's segments (type, u16 length, data) to a reader's callback, a display
/// set (up to its END segment) at a time, a second apart, as the demuxer does.
pub fn segments(mut b: &[u8], f: &mut dyn FnMut(&[u8], u64) -> bool) -> Result<()> {
    let mut pts = 90_000u64;
    while !b.is_empty() {
        let mut at = 0;
        while at + 3 <= b.len() {
            let end = b[at] == 0x80;
            at += 3 + usize::from(u16::from_be_bytes([b[at + 1], b[at + 2]]));
            if end {
                break;
            }
        }
        // A cut-short segment goes to the reader as it is.
        let at = if at == 0 { b.len() } else { at.min(b.len()) };
        if !f(&b[..at], pts) {
            break;
        }
        b = &b[at..];
        pts += 90_000;
    }
    Ok(())
}

/// A disc held in memory, stream files included.
#[derive(Default)]
pub struct Memory(pub Vec<(String, Vec<u8>)>);

impl Memory {
    /// A base disc: for each file, its name's length (a byte), its name, its length (u32) and its
    /// bytes.
    pub fn parse(mut b: &[u8]) -> Memory {
        let mut files = Vec::new();
        while let Some((&n, rest)) = b.split_first() {
            let (name, rest) = rest.split_at(usize::from(n));
            let (len, rest) = rest.split_at(4);
            let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
            let (bytes, rest) = rest.split_at(len);
            files.push((String::from_utf8_lossy(name).into_owned(), bytes.to_vec()));
            b = rest;
        }
        Memory(files)
    }

    /// Writes patches over the files: the file's number, an offset (u16), a length (u16) and that
    /// many bytes; a length of 0 cuts the file at the offset. `backup` writes the BACKUP copy of a
    /// patched file too, so that the damage can't be repaired from it.
    pub fn patch(&mut self, mut b: &[u8], backup: bool) {
        while b.len() >= 5 && !self.0.is_empty() {
            let file = usize::from(b[0]) % self.0.len();
            let at = usize::from(u16::from_be_bytes([b[1], b[2]]));
            let n = usize::from(u16::from_be_bytes([b[3], b[4]])).min(b.len() - 5);
            let twin = self.0[file].0.replacen("BDMV/", "BDMV/BACKUP/", 1);
            let twin = self.0.iter().position(|(name, _)| backup && *name == twin);
            for i in [Some(file), twin].into_iter().flatten() {
                let bytes = &mut self.0[i].1;
                if n == 0 {
                    bytes.truncate(at);
                } else {
                    if bytes.len() < at + n {
                        bytes.resize(at + n, 0);
                    }
                    bytes[at..at + n].copy_from_slice(&b[5..5 + n]);
                }
            }
            b = &b[5 + n..];
        }
    }

    fn get(&self, name: &str) -> Result<&Vec<u8>> {
        self.0
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, b)| b)
            .ok_or_else(|| Error::file(name, "not on this disc"))
    }
}

impl Source for Memory {
    fn read_file(&self, name: &str, max: i64) -> Result<Vec<u8>> {
        let b = self.get(name)?;
        Ok(b[..usize::try_from(max).map_or(b.len(), |m| m.min(b.len()))].to_vec())
    }

    fn extents(&self, name: &str) -> Result<Vec<FileExtent>> {
        let length = self.get(name)?.len() as i64;
        Ok(vec![FileExtent { path: name.to_string(), offset: 0, length }])
    }

    fn list(&self, dir: &str) -> Result<Vec<String>> {
        let prefix = format!("{}/", dir.trim_matches('/').to_ascii_uppercase());
        let out: BTreeSet<String> = self
            .0
            .iter()
            .filter(|(n, _)| {
                let up = n.to_ascii_uppercase();
                up.starts_with(&prefix) && !up[prefix.len()..].contains('/')
            })
            .map(|(n, _)| n[prefix.len()..].to_string())
            .collect();
        Ok(out.into_iter().collect())
    }

    fn files(&self) -> Vec<String> {
        let mut out: Vec<String> = self.0.iter().map(|(n, _)| n.clone()).collect();
        out.sort();
        out
    }

    fn open(&self, name: &str) -> Result<Arc<dyn Image>> {
        Ok(Arc::new(self.get(name)?.clone()))
    }

    fn describe(&self) -> String {
        "fuzz".into()
    }
}
