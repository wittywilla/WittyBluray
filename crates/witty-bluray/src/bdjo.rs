// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BDMV/BDJO/xxxxx.bdjo: a BD-J object, the Java counterpart of a movie object. It lists the
//! applications of a title (their JAR files and first classes), which playlists they may play,
//! the keys they want and the files they may read. Reading it needs no Java at all: its playlist
//! table says what the title plays even when the applications cannot run.

use crate::bytes::Rd;
use crate::open::Disc;
use crate::{Error, Result};
use std::collections::BTreeMap;

/// One .bdjo file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BDJObject {
    /// The object's name (five characters, no extension).
    pub name: String,
    /// The format version.
    pub version: String,
    /// A font in AUXDATA (empty = none).
    pub default_font: String,
    /// The graphics configuration the applications start with.
    pub havi_config: i32,
    /// The viewer's menu key is ignored.
    pub menu_call_mask: bool,
    /// The viewer's title search is ignored.
    pub title_search_mask: bool,
    /// What to load before the title starts.
    pub cache: Vec<BDJCacheItem>,
    /// Playlists the applications may play.
    pub playlists: Vec<i32>,
    /// Every playlist on the disc may be played.
    pub access_to_all: bool,
    /// The first listed playlist plays as the title starts.
    pub autostart_first: bool,
    /// The title's applications.
    pub apps: Vec<BDJApp>,
    /// The 11 remote keys the title wants, top bit first.
    pub key_interest: u32,
    /// The folders the applications may read ("." = all).
    pub file_access: Vec<String>,
}

/// A JAR file or folder to load before the title starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BDJCacheItem {
    /// A folder rather than a JAR.
    pub dir: bool,
    /// Its name.
    pub name: String,
    /// `*.*` = always; `%%%` = when no language matches.
    pub lang: String,
}

/// One application of the title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BDJApp {
    /// 1 = starts by itself, 2 = another application starts it.
    pub control: i32,
    /// 1 = BD-J.
    pub type_: i32,
    /// The organisation ID.
    pub org: u32,
    /// The application ID.
    pub id: u16,
    /// Its priority.
    pub priority: i32,
    /// Its binding.
    pub binding: i32,
    /// Its visibility.
    pub visibility: i32,
    /// Its names, by language.
    pub names: BTreeMap<String, String>,
    /// Its icon.
    pub icon: String,
    /// The JAR file's name, without .jar.
    pub base_dir: String,
    /// Its class path.
    pub class_path: String,
    /// Its first class.
    pub initial_class: String,
    /// The parameters it starts with.
    pub params: Vec<String>,
}

impl BDJObject {
    /// The applications that start with the title.
    pub fn autostart(&self) -> Vec<&BDJApp> {
        self.apps.iter().filter(|a| a.control == 1).collect()
    }
}

/// What Go's `Sscanf("%d")` takes from a short string: leading spaces, a sign, digits.
fn scan_int(s: &str) -> Option<i32> {
    let t = s.trim_start_matches(' ');
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = t.chars().take_while(char::is_ascii_digit).collect();
    let v: i32 = digits.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// Parses one .bdjo file.
pub fn parse_bdj_object(name: &str, b: &[u8]) -> Result<BDJObject> {
    let mut r = Rd::new(b);
    if r.str(0, 4) != "BDJO" {
        return Err(Error::parse("not a BD-J object"));
    }
    let mut o = BDJObject { name: name.to_string(), version: r.str(4, 4), ..Default::default() };
    let mut p: i64 = 48; // after the signature, the version and the address table

    // Terminal information.
    let f = r.str(p + 4, 5);
    if f != "*****" {
        o.default_font = f.trim().to_string();
    }
    let flags = r.u8(p + 9);
    o.havi_config = i32::from(flags >> 4);
    o.menu_call_mask = flags & 8 != 0;
    o.title_search_mask = flags & 4 != 0;
    p += 14;

    // Application cache.
    let mut n = i64::from(r.u8(p + 4));
    p += 6;
    let mut i = 0;
    while i < n && !r.failed() {
        o.cache.push(BDJCacheItem { dir: r.u8(p) == 2, name: r.str(p + 1, 5), lang: r.str(p + 6, 3) });
        p += 12;
        i += 1;
    }

    // Accessible playlists.
    let w = r.u32(p + 4);
    n = i64::from(w >> 21);
    o.access_to_all = w & (1 << 20) != 0;
    o.autostart_first = w & (1 << 19) != 0;
    p += 8;
    i = 0;
    while i < n && !r.failed() {
        if let Some(num) = scan_int(&r.str(p, 5)) {
            o.playlists.push(num);
        }
        p += 6;
        i += 1;
    }

    // Application management table.
    n = i64::from(r.u8(p + 4));
    p += 6;
    i = 0;
    while i < n && !r.failed() {
        let (a, next) = parse_bdj_app(&mut r, p);
        o.apps.push(a);
        p = next;
        i += 1;
    }

    o.key_interest = r.u32(p);
    p += 4;
    let l = i64::from(r.u16(p));
    let s = r.str(p + 2, l);
    if !s.is_empty() {
        o.file_access = s.split(';').map(str::to_string).collect();
    }
    r.check().map_err(|e| Error::parse(format!("{name}.bdjo: {e}")))?;
    Ok(o)
}

fn parse_bdj_app(r: &mut Rd<'_>, mut p: i64) -> (BDJApp, i64) {
    let mut a = BDJApp {
        control: i32::from(r.u8(p)),
        type_: i32::from(r.u8(p + 1) >> 4),
        org: r.u32(p + 2),
        id: r.u16(p + 6),
        ..Default::default()
    };
    p += 8 + 10;
    let profiles = i64::from(r.u16(p) >> 12);
    p += 2 + profiles * 6;
    a.priority = i32::from(r.u8(p));
    let f = r.u8(p + 1);
    a.binding = i32::from(f >> 6);
    a.visibility = i32::from(f >> 4) & 3;
    p += 2;
    // Names: language and text records, kept to an even length.
    let l = i64::from(r.u16(p));
    let mut q = p + 2;
    let end = q + l;
    while q + 4 <= end && !r.failed() {
        let k = i64::from(r.u8(q + 3));
        let lang = r.str(q, 3);
        let text = r.str(q + 4, k);
        a.names.insert(lang, text);
        q += 4 + k;
    }
    p += 2 + l + (l & 1);
    // Strings with one length byte, padded so length byte and text are even.
    let text = |r: &mut Rd<'_>, p: &mut i64| -> String {
        let k = i64::from(r.u8(*p));
        let s = r.str(*p + 1, k);
        *p += 1 + k + 1 - (k & 1);
        s
    };
    a.icon = text(r, &mut p);
    p += 2; // icon flags
    a.base_dir = text(r, &mut p);
    a.class_path = text(r, &mut p);
    a.initial_class = text(r, &mut p);
    let l = i64::from(r.u8(p));
    let mut q = p + 1;
    let end = q + l;
    while q < end && !r.failed() {
        let k = i64::from(r.u8(q));
        a.params.push(r.str(q + 1, k));
        q += 1 + k;
    }
    p += 1 + l + 1 - (l & 1);
    (a, p)
}

/// Accepts the five-character names a disc's tables use, so a name from a damaged or hostile
/// table can never reach outside its folder.
pub fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 16 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Disc {
    /// Reads a BD-J object by name, from its backup copy if it is damaged.
    pub fn bdj_object(&self, name: &str) -> Result<BDJObject> {
        if !safe_name(name) {
            return Err(Error::other(format!("{name:?} is not a BD-J object name")));
        }
        self.read_structure(&format!("BDJO/{name}.bdjo"), |b| parse_bdj_object(name, b)).map(|(v, _)| v)
    }

    /// Reads a file of the disc's program by its path under BDMV.
    pub fn read_program_file(&self, rel: &str, max: i64) -> Result<Vec<u8>> {
        match &self.source {
            Some(s) => s.read_file(&format!("{}/{rel}", self.layout.root), max),
            None => Err(Error::other("the disc has no source")),
        }
    }
}
