// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A static look at a disc's Java (BD-J) programs for the playlists they name. Nothing is run: the
//! JAR files are opened as the ZIP archives they are and each class file's constants and bytecode
//! are read for playlist numbers. A program names a playlist as a locator string
//! ("bd://0.PLAYLIST:00800"), as a five-digit name, or as a plain number it pushes; the first is
//! strong evidence, the last weak, since any number can be a coincidence. A program that computes
//! its playlist, or keeps its strings scrambled, shows nothing here, and then the structure
//! decides.
//!
//! JAR files are ZIP archives (ZIP64 too) whose entries are stored or deflated. The directory is read here,
//! with every offset and length checked against the file; only a deflated entry needs
//! `miniz_oxide`, which inflates into a buffer of a fixed limit.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::bdjo::safe_name;
use crate::bytes::Rd;
use crate::open::Disc;

fn is_zero(n: &i32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_empty<T>(v: &[T]) -> bool {
    v.is_empty()
}

/// One playlist a disc's Java program names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BDJHint {
    /// The playlist's number.
    pub playlist: i32,
    /// String constants that name the playlist in a locator or as an .mpls file.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub locators: i32,
    /// Constants that are just its five digits.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub names: i32,
    /// Integer constants in bytecode equal to its number.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub numbers: i32,
    /// A BD-J object's table of playable playlists has it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub listed: bool,
}

/// What the static look found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BDJHints {
    /// By playlist number.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub hints: Vec<BDJHint>,
    /// BD-J objects read.
    pub objects: i32,
    /// JAR files read.
    pub jars: i32,
    /// Class files read.
    pub classes: i32,
    /// A limit was reached (too many or too large JARs or classes) before everything had been read.
    #[serde(default, skip_serializing_if = "is_false")]
    pub incomplete: bool,
}

impl BDJHints {
    /// What was found for a playlist, if anything.
    pub fn hint(&self, playlist: i32) -> Option<&BDJHint> {
        let i = self.hints.partition_point(|h| h.playlist < playlist);
        self.hints.get(i).filter(|h| h.playlist == playlist)
    }
}

// Limits on the static look: it runs when a BD-J disc is ranked, possibly on a small machine.
const MAX_BDJ_JARS: i32 = 32;
const MAX_BDJ_JAR_BYTES: usize = 16 << 20;
/// Compressed, over all JARs.
const MAX_BDJ_TOTAL_BYTES: i64 = 48 << 20;
const MAX_BDJ_CLASS_BYTES: usize = 4 << 20;
const MAX_BDJ_INFLATED: i64 = 96 << 20;
const MAX_BDJ_CLASSES: i32 = 20000;
const MAX_BDJ_OBJECT_FILES: usize = 256;

impl Disc {
    /// Reads the disc's BD-J objects and JAR files for the playlists they name, without running
    /// anything. Only playlists the disc has are reported. Worked out once per opened disc; `None`
    /// when the disc has no BD-J object.
    pub fn bdj_static_hints(&self) -> Option<&BDJHints> {
        self.source.as_ref()?;
        self.bdj_hints.get_or_init(|| self.compute_bdj_hints()).as_ref()
    }

    fn compute_bdj_hints(&self) -> Option<BDJHints> {
        let src = self.source.as_deref()?;
        let root = &self.layout.root;
        let mut objs = src.list(&format!("{root}/BDJO")).unwrap_or_default();
        if objs.is_empty() {
            objs = src.list(&format!("{root}/BACKUP/BDJO")).unwrap_or_default();
        }
        let jars = src.list(&format!("{root}/JAR")).unwrap_or_default();
        if objs.is_empty() && jars.is_empty() {
            return None;
        }
        let mut h = BDJHints::default();
        let mut found: BTreeMap<i32, BDJHint> = BTreeMap::new();
        for (i, n) in objs.iter().enumerate() {
            if i >= MAX_BDJ_OBJECT_FILES {
                h.incomplete = true;
                break;
            }
            let ext = path4(n);
            let name = &n[..n.len() - ext.len()];
            if !ext.eq_ignore_ascii_case(".bdjo") || !safe_name(name) {
                continue;
            }
            let Ok(o) = self.bdj_object(name) else { continue };
            h.objects += 1;
            for &p in &o.playlists {
                if let Some(x) = hint(self, &mut found, p) {
                    x.listed = true;
                }
            }
        }
        let (mut total, mut inflated) = (0i64, 0i64);
        for n in &jars {
            if !path4(n).eq_ignore_ascii_case(".jar") {
                continue;
            }
            if h.jars >= MAX_BDJ_JARS || total >= MAX_BDJ_TOTAL_BYTES {
                h.incomplete = true;
                break;
            }
            let Ok(b) = src.read_file(&format!("{root}/JAR/{n}"), MAX_BDJ_JAR_BYTES as i64 + 1) else { continue };
            if b.len() > MAX_BDJ_JAR_BYTES {
                h.incomplete = true; // a ZIP cut short has no directory to read
                continue;
            }
            total += b.len() as i64;
            let Some(zip) = Zip::new(&b) else { continue };
            h.jars += 1;
            for f in &zip.files {
                if !f.name.ends_with(".class") {
                    continue;
                }
                if h.classes >= MAX_BDJ_CLASSES || inflated >= MAX_BDJ_INFLATED {
                    h.incomplete = true;
                    break;
                }
                let Some(cb) = zip.read(f, MAX_BDJ_CLASS_BYTES) else { continue };
                // What the archive says a file's size is decides nothing: at most
                // MAX_BDJ_CLASS_BYTES are inflated.
                inflated += cb.len() as i64;
                h.classes += 1;
                let (strs, ints) = class_constants(&cb);
                for s in &strs {
                    for n in playlist_numbers_in(s) {
                        if let Some(x) = hint(self, &mut found, n) {
                            if s.len() == 5 {
                                x.names += 1;
                            } else {
                                x.locators += 1;
                            }
                        }
                    }
                }
                for v in ints {
                    if (0..=99999).contains(&v)
                        && let Some(x) = hint(self, &mut found, v)
                    {
                        x.numbers += 1;
                    }
                }
            }
        }
        h.hints = found.into_values().collect();
        Some(h)
    }
}

/// The hint for a playlist; none for a number that is not a playlist of this disc, which is
/// counted nowhere.
fn hint<'a>(d: &Disc, found: &'a mut BTreeMap<i32, BDJHint>, n: i32) -> Option<&'a mut BDJHint> {
    if !d.playlists.contains_key(&n) {
        return None;
    }
    Some(found.entry(n).or_insert_with(|| BDJHint { playlist: n, ..Default::default() }))
}

/// A file name's extension, when it has one of up to four letters.
fn path4(n: &str) -> &str {
    match n.rfind('.') {
        Some(i) if n.len() - i <= 5 => &n[i..],
        _ => "",
    }
}

/// Finds the playlists a string constant names: the whole string when it is five digits, or each
/// five-digit run in a string that reads as a locator or a playlist file ("PLAYLIST:00800",
/// "00800.mpls").
pub(crate) fn playlist_numbers_in(s: &str) -> Vec<i32> {
    if s.len() < 5 || s.len() > 512 {
        return Vec::new();
    }
    let up = s.to_uppercase();
    let whole = s.len() == 5;
    if !whole && !up.contains("PLAYLIST") && !up.contains(".MPLS") && !up.contains("BD://") {
        return Vec::new();
    }
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let (mut j, mut v) = (i, 0i32);
        while j < b.len() && b[j].is_ascii_digit() {
            if j - i < 9 {
                v = v * 10 + i32::from(b[j] - b'0');
            }
            j += 1;
        }
        if j - i == 5 {
            out.push(v);
        }
        i = j;
    }
    if whole && out.len() != 1 {
        return Vec::new();
    }
    out
}

// ------------------------------------------------------------------------------------- ZIP

/// One entry of a ZIP archive's central directory.
pub(crate) struct ZipFile {
    pub(crate) name: String,
    method: u16,
    comp_size: u64,
    /// Where its local header lies (the archive's own offset plus any data before the archive).
    header: i64,
}

/// The directory of a ZIP archive held in memory.
pub(crate) struct Zip<'a> {
    b: &'a [u8],
    pub(crate) files: Vec<ZipFile>,
}

fn le16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

fn le32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn le64(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o.checked_add(8)?)?.try_into().ok()?))
}

impl<'a> Zip<'a> {
    /// Reads the directory; `None` when the bytes are not a ZIP archive. ZIP64 is read too (the
    /// locator and record that sit before the plain end record when a count or offset does not
    /// fit it, and the ZIP64 extra field of an entry), every offset and length checked against the
    /// bytes in hand.
    pub(crate) fn new(b: &'a [u8]) -> Option<Self> {
        let len = b.len();
        if len < 22 {
            return None;
        }
        // The end-of-directory record is in the last 64 KiB (it ends with a comment of up to that).
        let lo = len.saturating_sub(22 + 65535);
        let end = (lo..=len - 22).rev().find(|&i| le32(b, i) == Some(0x0605_4b50))?;
        let comment = usize::from(le16(b, end + 20)?);
        if end + 22 + comment > len {
            return None;
        }
        let mut records = u64::from(le16(b, end + 10)?);
        let mut dir_size = u64::from(le32(b, end + 12)?);
        let mut dir_off = u64::from(le32(b, end + 16)?);
        let mut dir_end = end;
        let mut wide = false;
        if records == 0xffff || dir_size == 0xffff_ffff || dir_off == 0xffff_ffff {
            // The record says "see ZIP64": the locator sits right before it.
            if let Some(at) = Self::end64_at(b, end) {
                records = le64(b, at + 32)?;
                dir_size = le64(b, at + 40)?;
                dir_off = le64(b, at + 48)?;
                dir_end = at;
                wide = true;
            }
        }
        let dir_size = i64::try_from(dir_size).ok()?;
        let dir_off = i64::try_from(dir_off).ok()?;
        let mut base = (dir_end as i64).checked_sub(dir_size)?.checked_sub(dir_off)?;
        let start = base + dir_off;
        if start < 0 || start >= len as i64 {
            return None;
        }
        // Data in front of the archive moves everything by `base`; but if the directory is where
        // it says, there is none.
        if base > 0 && Self::entry(b, dir_off as usize, 0).is_some() {
            base = 0;
        }
        let mut files = Vec::new();
        let mut o = usize::try_from(base + dir_off).ok()?;
        while let Some((f, next)) = Self::entry(b, o, base) {
            files.push(f);
            o = next;
        }
        // Without ZIP64 the count in the archive is 16 bits: only that much has to agree.
        let ok = if wide { files.len() as u64 == records } else { (files.len() as u16) == records as u16 };
        if !ok {
            return None;
        }
        Some(Self { b, files })
    }

    /// Where the ZIP64 end record lies, found through the locator in the 20 bytes before the
    /// plain end record. `None` when there is no locator or no record where it says.
    fn end64_at(b: &[u8], end: usize) -> Option<usize> {
        let loc = end.checked_sub(20)?;
        if le32(b, loc)? != 0x0706_4b50 {
            return None;
        }
        let off = usize::try_from(le64(b, loc + 8)?).ok()?;
        if le32(b, off) == Some(0x0606_4b50) {
            return Some(off);
        }
        // Data in front of the archive: the record ends just before the locator.
        let at = loc.checked_sub(56)?;
        (le32(b, at)? == 0x0606_4b50).then_some(at)
    }

    /// One central directory entry at `o`, and where the next begins.
    fn entry(b: &[u8], o: usize, base: i64) -> Option<(ZipFile, usize)> {
        if le32(b, o)? != 0x0201_4b50 {
            return None;
        }
        let method = le16(b, o + 10)?;
        let mut comp_size = u64::from(le32(b, o + 20)?);
        let uncomp_size = le32(b, o + 24)?;
        let name_len = usize::from(le16(b, o + 28)?);
        let extra_len = usize::from(le16(b, o + 30)?);
        let comment = usize::from(le16(b, o + 32)?);
        let mut header = u64::from(le32(b, o + 42)?);
        let name = b.get(o + 46..o + 46 + name_len)?;
        let extra_at = o + 46 + name_len;
        let next = extra_at + extra_len + comment;
        if next > b.len() {
            return None;
        }
        // The ZIP64 extra field (id 1) holds, in this order, only the values the plain fields
        // gave up: sizes, then the header offset.
        let (mut x, extra_end) = (extra_at, extra_at + extra_len);
        while x + 4 <= extra_end {
            let (id, size) = (le16(b, x)?, usize::from(le16(b, x + 2)?));
            let (data, data_end) = (x + 4, (x + 4 + size).min(extra_end));
            if id == 1 {
                let mut p = data;
                let mut take = || {
                    let v = if p + 8 <= data_end { le64(b, p) } else { None };
                    p += 8;
                    v
                };
                if uncomp_size == 0xffff_ffff {
                    take()?;
                }
                if comp_size == 0xffff_ffff {
                    comp_size = take()?;
                }
                if header == 0xffff_ffff {
                    header = take()?;
                }
                break;
            }
            x = data_end;
        }
        let header = i64::try_from(header).ok()?.checked_add(base)?;
        Some((ZipFile { name: String::from_utf8_lossy(name).into_owned(), method, comp_size, header }, next))
    }

    /// The bytes of an entry, at most `limit` of them: stored or deflated. `None` for any other
    /// method or a local header that is not where the directory says. A cut-short or damaged
    /// stream gives what could be read, as the class reader copes with that.
    pub(crate) fn read(&self, f: &ZipFile, limit: usize) -> Option<Vec<u8>> {
        let h = usize::try_from(f.header).ok()?;
        if le32(self.b, h)? != 0x0403_4b50 {
            return None;
        }
        let n = usize::from(le16(self.b, h + 26)?);
        let e = usize::from(le16(self.b, h + 28)?);
        let start = h.checked_add(30 + n + e)?;
        if start > self.b.len() {
            return None;
        }
        let end = start.saturating_add(usize::try_from(f.comp_size).unwrap_or(usize::MAX)).min(self.b.len());
        let data = &self.b[start..end];
        match f.method {
            0 => Some(data[..data.len().min(limit)].to_vec()),
            8 => Some(match miniz_oxide::inflate::decompress_to_vec_with_limit(data, limit) {
                Ok(v) => v,
                Err(mut e) => {
                    e.output.truncate(limit);
                    e.output
                }
            }),
            _ => None,
        }
    }
}

// --------------------------------------------------------------------------- class files

#[derive(Clone, Copy, Default)]
struct CpEntry {
    tag: u8,
    /// Utf8: where the bytes are, and how many.
    off: usize,
    len: usize,
    /// String: the Utf8 index.
    ref_: usize,
    /// Integer.
    val: i32,
}

/// A class's constant pool has a 16-bit count, so no class names more strings than this. Its bytecode can push
/// more numbers than its pool holds (bipush and sipush carry their own), so those get four times the room.
const MAX_CLASS_STRINGS: usize = 1 << 16;
const MAX_CLASS_INTS: usize = 1 << 18;

/// Reads a Java class file without loading it: the string constants its code uses, and the
/// integer constants its bytecode pushes or switches on (bipush, sipush, ldc of an integer,
/// lookupswitch keys). A file that is not a class, or is cut short, gives what was read up to
/// there. Nothing in the file is executed.
pub fn class_constants(b: &[u8]) -> (Vec<String>, Vec<i32>) {
    let mut r = Rd::new(b);
    if r.u32(0) != 0xcafe_babe {
        return (Vec::new(), Vec::new());
    }
    let n = usize::from(r.u16(8));
    let mut cp = vec![CpEntry::default(); n];
    let mut o: i64 = 10;
    let mut bad_tag = false;
    let mut i = 1;
    while i < n && !r.failed() {
        let tag = r.u8(o);
        cp[i].tag = tag;
        match tag {
            1 => {
                let l = i64::from(r.u16(o + 1));
                if !r.fits(o + 3, l) {
                    break;
                }
                cp[i].off = (o + 3) as usize;
                cp[i].len = l as usize;
                o += 3 + l;
            }
            3 => {
                cp[i].val = r.u32(o + 1) as i32;
                o += 5;
            }
            4 => o += 5,
            5 | 6 => {
                o += 9;
                i += 1; // takes two slots
            }
            7 | 16 | 19 | 20 => o += 3,
            8 => {
                cp[i].ref_ = usize::from(r.u16(o + 1));
                o += 3;
            }
            9..=12 | 17 | 18 => o += 5,
            15 => o += 4,
            _ => {
                bad_tag = true;
                break;
            }
        }
        i += 1;
    }
    if r.failed() || bad_tag {
        return (Vec::new(), Vec::new());
    }
    let utf = |i: usize| -> Option<&[u8]> {
        if i == 0 || i >= n || cp[i].tag != 1 {
            return None;
        }
        Some(&b[cp[i].off..cp[i].off + cp[i].len])
    };
    let mut strs: Vec<String> = Vec::new();
    let mut ints: Vec<i32> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for e in cp.iter().skip(1) {
        if e.tag == 8
            && seen.insert(e.ref_)
            && let Some(s) = utf(e.ref_)
            && strs.len() < MAX_CLASS_STRINGS
        {
            strs.push(String::from_utf8_lossy(s).into_owned());
        }
    }
    // access, this, super, interfaces
    o += 6;
    o += 2 + 2 * i64::from(r.u16(o));
    // Fields have no code to read; methods' Code attributes are scanned.
    for scan in [false, true] {
        let nm = r.u16(o);
        o += 2;
        let mut m = 0;
        while m < nm && !r.failed() {
            o += 6;
            let na = r.u16(o);
            o += 2;
            let mut a = 0;
            while a < na && !r.failed() {
                let is_code = utf(usize::from(r.u16(o))).is_some_and(|s| s == b"Code");
                let l = i64::from(r.u32(o + 2));
                if !r.fits(o + 6, l) {
                    break;
                }
                if is_code && scan {
                    let at = (o + 6) as usize;
                    scan_code(&b[at..at + l as usize], &cp, &mut ints);
                }
                o += 6 + l;
                a += 1;
            }
            m += 1;
        }
    }
    (strs, ints)
}

/// Reads the integers a method's bytecode pushes or switches on.
fn scan_code(attr: &[u8], cp: &[CpEntry], ints: &mut Vec<i32>) {
    let mut c = Rd::new(attr);
    let cl = i64::from(c.u32(4));
    if c.failed() || !c.fits(8, cl) {
        return;
    }
    let code = &attr[8..8 + cl as usize];
    let be32 = |o: usize| i32::from_be_bytes([code[o], code[o + 1], code[o + 2], code[o + 3]]);
    let be16 = |o: usize| u16::from_be_bytes([code[o], code[o + 1]]);
    let mut add = |v: i32| {
        if ints.len() < MAX_CLASS_INTS {
            ints.push(v);
        }
    };
    let mut pc = 0usize;
    while pc < code.len() {
        let op = code[pc];
        let need = |k: usize| pc + k <= code.len();
        match op {
            0x10 if need(2) => {
                add(i32::from(code[pc + 1] as i8)); // bipush
                pc += 2;
            }
            0x11 if need(3) => {
                add(i32::from(be16(pc + 1) as i16)); // sipush
                pc += 3;
            }
            0x12 if need(2) => {
                // ldc
                let i = usize::from(code[pc + 1]);
                if i < cp.len() && cp[i].tag == 3 {
                    add(cp[i].val);
                }
                pc += 2;
            }
            0x13 if need(3) => {
                // ldc_w
                let i = usize::from(be16(pc + 1));
                if i < cp.len() && cp[i].tag == 3 {
                    add(cp[i].val);
                }
                pc += 3;
            }
            0xaa => {
                // tableswitch
                let p = (pc + 4) & !3;
                if p + 12 > code.len() {
                    return;
                }
                let (lo, hi) = (i64::from(be32(p + 4)), i64::from(be32(p + 8)));
                if hi < lo || hi - lo > 1 << 16 {
                    return;
                }
                pc = p + 12 + (hi - lo + 1) as usize * 4;
            }
            0xab => {
                // lookupswitch
                let p = (pc + 4) & !3;
                if p + 8 > code.len() {
                    return;
                }
                let np = i64::from(be32(p + 4));
                if !(0..=1 << 16).contains(&np) || p + 8 + np as usize * 8 > code.len() {
                    return;
                }
                for k in 0..np as usize {
                    add(be32(p + 8 + k * 8));
                }
                pc = p + 8 + np as usize * 8;
            }
            0xc4 => {
                // wide
                if need(2) && code[pc + 1] == 0x84 {
                    pc += 6;
                } else {
                    pc += 4;
                }
            }
            _ => pc += jvm_length(op),
        }
    }
}

/// The length in bytes of a JVM instruction that has no variable part.
fn jvm_length(op: u8) -> usize {
    match op {
        0x10 | 0x12 | 0x15..=0x19 | 0x36..=0x3a | 0xa9 | 0xbc => 2,
        0x11 | 0x13 | 0x14 | 0x84 | 0x99..=0xa8 | 0xb2..=0xb8 | 0xbb | 0xbd | 0xc0 | 0xc1 | 0xc6 | 0xc7 => 3,
        0xc5 => 4,
        0xb9 | 0xba | 0xc8 | 0xc9 => 5,
        _ => 1,
    }
}
