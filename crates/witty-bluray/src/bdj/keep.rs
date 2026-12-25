// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's storage. While a disc plays, its Java writes to a folder of that session alone, which goes with the
//! session. What a disc needs to carry on where it was (bookmarks and scores: the small files its applications put in
//! folders of their own, as BD-J has it) is copied out when the session ends well, and given to the same disc's next
//! session. Discs are told apart by their whole program, and no disc is ever given the folder this is kept in.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The most that is kept of one disc: a bookmark is a few bytes.
pub(crate) const MOST_KEPT: u64 = 1 << 20;
const MOST_FILES: usize = 256;
/// The most files and folders a disc's storage and temporary area may hold together.
const MOST_ENTRIES: usize = 4096;
const DEEPEST: usize = 8;

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// A disc's name here: worked out from every file of its program, so that a disc with another program is another disc,
/// whatever it calls itself.
pub(crate) fn key(program: &Path) -> io::Result<String> {
    fn files(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = format!("{rel}/{}", e.file_name().to_string_lossy());
            if e.file_type()?.is_dir() {
                files(&e.path(), &name, out)?;
            } else {
                out.push((name, e.path()));
            }
        }
        Ok(())
    }
    let mut all = Vec::new();
    files(program, "", &mut all)?;
    all.sort();
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    for (name, path) in all {
        let mut one = Sha256::new();
        let mut f = fs::File::open(path)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            one.update(&buf[..n]);
        }
        h.update((name.len() as u64).to_be_bytes());
        h.update(name.as_bytes());
        h.update(one.finalize());
    }
    Ok(hex(&h.finalize()))
}

/// A name that means the same on every system.
fn name_ok(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    !s.is_empty()
        && s.len() <= 64
        && !device
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The files of a disc's applications under a folder: `<organisation>/<application>/...`, the first two in hex.
/// `None` when they are more than is kept. Links and everything else that is no plain file are passed over.
fn bookmarks(root: &Path) -> Option<Vec<(PathBuf, u64)>> {
    let (mut out, mut total, mut seen) = (Vec::new(), 0u64, 0usize);
    let mut todo = vec![(PathBuf::new(), 0usize)];
    while let Some((rel, depth)) = todo.pop() {
        let Ok(rd) = fs::read_dir(root.join(&rel)) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > MOST_ENTRIES {
                return None;
            }
            let name = e.file_name();
            let (Some(name), Ok(m)) = (name.to_str(), fs::symlink_metadata(e.path())) else { continue };
            let id = name.len() <= 8 && name.chars().all(|c| c.is_ascii_hexdigit());
            if !name_ok(name) || (depth < 2 && !id) {
                continue;
            }
            if m.is_dir() && depth < DEEPEST {
                todo.push((rel.join(name), depth + 1));
            } else if m.is_file() && depth >= 2 {
                total += m.len();
                out.push((rel.join(name), m.len()));
            }
            if total > MOST_KEPT || out.len() > MOST_FILES {
                return None;
            }
        }
    }
    Some(out)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let Some(files) = bookmarks(from) else { return Err(io::Error::other("it holds more than is kept")) };
    for (rel, len) in files {
        let mut b = Vec::new();
        fs::File::open(from.join(&rel))?.take(len).read_to_end(&mut b)?;
        let p = to.join(&rel);
        if let Some(in_) = p.parent() {
            fs::create_dir_all(in_)?;
        }
        fs::write(p, b)?;
    }
    Ok(())
}

/// Gives a session's empty storage what is kept of its disc.
pub(crate) fn bring(kept: &Path, store: &Path) -> io::Result<()> {
    fs::create_dir_all(store)?;
    if !kept.is_dir() {
        return Ok(());
    }
    copy(kept, store)
}

/// Keeps what a disc needs of a session's storage, in place of what was kept before. Called once its Java is gone.
pub(crate) fn keep(store: &Path, kept: &Path) -> io::Result<()> {
    let Some(files) = bookmarks(store) else {
        return Err(io::Error::other("it holds more than is kept"));
    };
    if files.is_empty() {
        clear(kept);
        return Ok(());
    }
    // Beside the old one first: a run that is cut short leaves that as it was.
    let new = kept.with_extension(format!("{}.new", std::process::id()));
    clear(&new);
    copy(store, &new).inspect_err(|_| clear(&new))?;
    clear(kept);
    fs::rename(&new, kept).inspect_err(|_| clear(&new))
}

/// Whether folders hold more than this many bytes, or more files than any disc has.
pub(crate) fn over(dirs: &[PathBuf], most: u64) -> bool {
    let (mut total, mut seen) = (0u64, 0usize);
    let mut todo = dirs.to_vec();
    while let Some(d) = todo.pop() {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if let Ok(m) = fs::symlink_metadata(e.path()) {
                if m.is_dir() {
                    todo.push(e.path());
                } else {
                    total = total.saturating_add(m.len());
                }
            }
            if total > most || seen > MOST_ENTRIES {
                return true;
            }
        }
    }
    false
}

/// Removes a folder and all that is in it, a disc's folders without leave to change them too.
pub(crate) fn clear(dir: &Path) {
    if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            let _ = fs::set_permissions(&d, fs::Permissions::from_mode(0o700));
            let Ok(rd) = fs::read_dir(&d) else { continue };
            // Never through a link: `file_type` doesn't follow one.
            todo.extend(rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
        }
    }
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::TempDir;

    fn put(p: &Path, b: &[u8]) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b).unwrap();
    }

    #[test]
    fn only_bookmarks_are_kept() {
        let t = TempDir::new();
        let (store, kept, next) = (t.path().join("store"), t.path().join("kept"), t.path().join("next"));
        put(&store.join("7fff/1/save/mark.txt"), b"one");
        for not in ["loose.txt", "7fff/loose.txt", "buda/1/big.bin", "7fff/1/.hidden", "7fff/1/a b", "7fff/1/NUL.txt"] {
            put(&store.join(not), b"x");
        }
        put(&t.path().join("outside"), b"secret");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path().join("outside"), store.join("7fff/1/link")).unwrap();
            std::os::unix::fs::symlink(t.path(), store.join("7fff/2")).unwrap();
        }
        keep(&store, &kept).unwrap();
        bring(&kept, &next).unwrap();
        for d in [&kept, &next] {
            assert_eq!(fs::read(d.join("7fff/1/save/mark.txt")).unwrap(), b"one");
            assert_eq!(bookmarks(d).unwrap().len(), 1);
            assert!(!over(std::slice::from_ref(d), 3) && over(std::slice::from_ref(d), 2), "nothing else is there");
        }
        // More than a bookmark is not kept, and what was kept before stays.
        put(&store.join("7fff/1/big"), &vec![0; MOST_KEPT as usize]);
        assert!(keep(&store, &kept).is_err());
        assert_eq!(bookmarks(&kept).unwrap().len(), 1);
        // A disc that removes its files has nothing kept.
        clear(&store);
        fs::create_dir_all(&store).unwrap();
        keep(&store, &kept).unwrap();
        assert!(!kept.exists());
        assert_eq!(fs::read_dir(t.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("new")).count(), 0);
    }

    #[test]
    fn a_disc_is_its_whole_program() {
        let t = TempDir::new();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        for d in [&a, &b] {
            put(&d.join("BDMV/index.bdmv"), b"INDX");
            put(&d.join("BDMV/JAR/00000.jar"), b"program");
        }
        assert_eq!(key(&a).unwrap(), key(&b).unwrap());
        assert_eq!(key(&a).unwrap().len(), 64);
        put(&b.join("BDMV/JAR/00000.jar"), b"another");
        assert_ne!(key(&a).unwrap(), key(&b).unwrap());
    }

    #[test]
    fn too_many_files_are_too_much() {
        let t = TempDir::new();
        assert!(!over(&[t.path().to_path_buf()], 10));
        for i in 0..=MOST_ENTRIES {
            fs::write(t.path().join(i.to_string()), b"").unwrap();
        }
        assert!(over(&[t.path().to_path_buf()], 10));
    }

    #[cfg(unix)]
    #[test]
    fn folders_without_leave_go_too() {
        use std::os::unix::fs::PermissionsExt;
        let t = TempDir::new();
        let d = t.path().join("d");
        put(&d.join("in/file"), b"x");
        fs::set_permissions(d.join("in"), fs::Permissions::from_mode(0o500)).unwrap();
        clear(&d);
        assert!(!d.exists());
    }
}
