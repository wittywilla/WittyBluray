// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The Java programs report: which platform classes a disc's JAR names that the runtime does not
//! have, and which Java library classes it names. No class is run.

use std::collections::{BTreeMap, BTreeSet};

use super::RUNTIME_JAR;
use crate::bdjstatic::Zip;
use crate::{Error, Result};

/// The most a class file may hold.
const CLASS_MAX: usize = 16 << 20;

/// Reads a disc's JAR file and lists the platform classes its code names that the runtime does not
/// have (class -> classes naming it), and how many classes the JAR holds. A disc that names a
/// missing class fails only if it reaches that code, but this is the quickest way to learn what a
/// retail disc needs.
pub fn missing_classes(jar: &[u8]) -> Result<(BTreeMap<String, Vec<String>>, usize)> {
    let rt = Zip::new(RUNTIME_JAR).ok_or_else(|| Error::other("the runtime's jar is damaged"))?;
    let have: BTreeSet<&str> = rt.files.iter().map(|f| f.name.strip_suffix(".class").unwrap_or(&f.name)).collect();
    let z = Zip::new(jar).ok_or_else(|| Error::other("not a JAR file"))?;
    let own: BTreeSet<&str> = z.files.iter().filter(|f| f.name.ends_with(".class")).map(|f| f.name.trim_end_matches(".class")).collect();
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut n = 0;
    for f in &z.files {
        let Some(stem) = f.name.strip_suffix(".class") else { continue };
        let Some(b) = z.read(f, CLASS_MAX) else { continue };
        let Ok(names) = class_refs(&b) else { continue };
        n += 1;
        for c in names {
            if platform_name(&c) && !have.contains(c.as_str()) && !own.contains(c.as_str()) {
                missing.entry(c).or_default().push(stem.to_string());
            }
        }
    }
    Ok((missing, n))
}

/// Lists the classes a disc's JAR names from the Java library itself: what [`super::Java::refused`]
/// then checks against the sandbox.
pub fn jdk_classes(jar: &[u8]) -> Result<Vec<String>> {
    let z = Zip::new(jar).ok_or_else(|| Error::other("not a JAR file"))?;
    let own: BTreeSet<&str> = z.files.iter().map(|f| f.name.strip_suffix(".class").unwrap_or(&f.name)).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in &z.files {
        if !f.name.ends_with(".class") {
            continue;
        }
        let Some(b) = z.read(f, CLASS_MAX) else { continue };
        let Ok(names) = class_refs(&b) else { continue };
        for c in names {
            let lib = ["java/", "javax/", "org/w3c/", "org/xml/"].iter().any(|p| c.starts_with(p));
            if !own.contains(c.as_str()) && !seen.contains(&c) && !platform_name(&c) && lib {
                seen.insert(c.clone());
                out.push(c);
            }
        }
    }
    Ok(out)
}

/// The platform's own packages: the runtime carries these.
fn platform_name(c: &str) -> bool {
    ["org/havi/", "org/dvb/", "org/davic/", "org/bluray/", "javax/tv/", "javax/media/", "javax/microedition/"]
        .iter()
        .any(|p| c.starts_with(p))
}

/// Lists the classes a class file's constant pool names.
pub(crate) fn class_refs(b: &[u8]) -> Result<Vec<String>> {
    let bad = || Error::parse("damaged class file");
    let be16 = |o: usize| b.get(o..o + 2).map(|s| usize::from(u16::from_be_bytes([s[0], s[1]])));
    if b.len() < 10 || b[..4] != [0xca, 0xfe, 0xba, 0xbe] {
        return Err(bad());
    }
    let count = be16(8).ok_or_else(bad)?;
    let mut utf: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    let mut classes = Vec::new();
    let mut p = 10usize;
    let mut i = 1;
    while i < count {
        let tag = *b.get(p).ok_or_else(bad)?;
        match tag {
            1 => {
                let l = be16(p + 1).ok_or_else(bad)?;
                let s = b.get(p + 3..p + 3 + l).ok_or_else(bad)?;
                utf.insert(i, String::from_utf8_lossy(s).into_owned());
                p += 3 + l;
            }
            3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => p += 5,
            5 | 6 => {
                p += 9;
                i += 1;
            }
            7 => {
                classes.push(be16(p + 1).ok_or_else(bad)?);
                p += 3;
            }
            8 | 16 | 19 | 20 => p += 3,
            15 => p += 4,
            _ => return Err(bad()),
        }
        i += 1;
    }
    let mut out = Vec::with_capacity(classes.len().min(4096));
    for c in classes {
        let Some(s) = utf.get(&c) else { continue };
        let s = s.trim_start_matches('[');
        if !s.is_empty() {
            let s = s.strip_prefix('L').unwrap_or(s);
            out.push(s.strip_suffix(';').unwrap_or(s).to_string());
        }
    }
    Ok(out)
}
