// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BDMV/META/DL/bdmt_xxx.xml: the "disc library" a disc may carry, with its name and the names of
//! its titles in one file per language. It is plain XML and optional; studios fill it in
//! carelessly or not at all, so it is a label, never evidence.
//!
//! The engine reads it with a small tolerant tokenizer of its own: nothing is ever fetched or
//! followed out of the document (no external entities, no DTD), and reading stops after a fixed
//! number of tokens.

use crate::open::Disc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The disc library metadata in one language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscMeta {
    /// Three letters, from the file's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// The disc's name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Title number to name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub titles: BTreeMap<i32, String>,
    /// Every language the disc has such a file for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
}

/// The most read of one metadata file: a disc's name and thumbnail list are a few kilobytes.
const MAX_META_BYTES: usize = 1 << 20;

impl Disc {
    /// Reads the disc library metadata, in English when the disc has it and otherwise in its
    /// first language. `None` when the disc has none that reads. Worked out once per opened disc.
    pub fn meta(&self) -> Option<&DiscMeta> {
        let src = self.source.as_ref()?;
        self.meta.get_or_init(|| {
            let dir = format!("{}/META/DL", self.layout.root);
            let names = src.list(&dir).unwrap_or_default();
            let mut langs: Vec<String> = Vec::new();
            for n in &names {
                let low = n.to_lowercase();
                if low.starts_with("bdmt_")
                    && low.ends_with(".xml")
                    && low.len() == "bdmt_eng.xml".len()
                    && let Some(l) = low.get(5..8)
                {
                    langs.push(l.to_string());
                }
            }
            if langs.is_empty() {
                return None;
            }
            langs.sort();
            let mut order = vec!["eng".to_string()];
            order.extend(langs.iter().cloned());
            for l in &order {
                let want = format!("bdmt_{l}.xml");
                let mut found = None;
                for n in &names {
                    if n.to_lowercase() == want.to_lowercase() {
                        found = Some(n);
                    }
                }
                let Some(found) = found else { continue };
                let Ok(b) = src.read_file(&format!("{dir}/{found}"), MAX_META_BYTES as i64) else { continue };
                if let Some(mut m) = parse_disc_meta(&b) {
                    m.language = l.clone();
                    m.languages = langs.clone();
                    return Some(m);
                }
            }
            None
        });
        self.meta.get().and_then(|m| m.as_ref())
    }
}

/// One token of the document, as far as the metadata cares.
#[derive(Debug, PartialEq)]
enum Tok {
    Start { local: String, attrs: Vec<(String, String)> },
    End,
    Text(String),
    Other,
}

/// The part of a name after its namespace prefix.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 12);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "apos" => Some('\''),
                "quot" => Some('"'),
                _ => name.strip_prefix('#').and_then(|n| {
                    let v = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(v)
                }),
            };
            ch.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                // An entity nothing here defines stays as it was written.
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A forgiving reader of the tokens of an XML document. It ends at the first thing it cannot
/// read, as a decoder that errors would.
struct Lexer<'a> {
    s: &'a str,
    pos: usize,
    pending_end: bool,
}

impl<'a> Lexer<'a> {
    fn next(&mut self) -> Option<Tok> {
        if self.pending_end {
            self.pending_end = false;
            return Some(Tok::End);
        }
        let rest = &self.s[self.pos..];
        if rest.is_empty() {
            return None;
        }
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            self.pos += end;
            return Some(Tok::Text(decode_entities(&rest[..end])));
        }
        if let Some(body) = rest.strip_prefix("<!--") {
            let e = body.find("-->")?;
            self.pos += 4 + e + 3;
            return Some(Tok::Other);
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let e = body.find("]]>")?;
            self.pos += 9 + e + 3;
            return Some(Tok::Text(body[..e].to_string()));
        }
        if let Some(body) = rest.strip_prefix("<?") {
            let e = body.find("?>")?;
            let inner = &body[..e];
            self.pos += 2 + e + 2;
            if let Some(decl) = inner.strip_prefix("xml") {
                // A document in another encoding, or another version, is not read.
                let attr = |k: &str| -> Option<String> {
                    let i = decl.find(&format!("{k}="))?;
                    let v = decl[i + k.len() + 1..].trim_start();
                    let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                    let v = &v[1..];
                    Some(v[..v.find(q)?].to_string())
                };
                if let Some(enc) = attr("encoding")
                    && !enc.is_empty()
                    && !enc.eq_ignore_ascii_case("utf-8")
                {
                    return None;
                }
                if let Some(ver) = attr("version")
                    && !ver.is_empty()
                    && ver != "1.0"
                {
                    return None;
                }
            }
            return Some(Tok::Other);
        }
        if rest.starts_with("<!") {
            // A directive such as the DOCTYPE: quotes and nested brackets are skipped, and
            // nothing in it is followed.
            let mut depth = 1;
            let mut quote: Option<char> = None;
            for (i, c) in rest.char_indices().skip(1) {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, '"' | '\'') => quote = Some(c),
                    (None, '<') => depth += 1,
                    (None, '>') => {
                        depth -= 1;
                        if depth == 0 {
                            self.pos += i + 1;
                            return Some(Tok::Other);
                        }
                    }
                    _ => {}
                }
            }
            return None;
        }
        if let Some(body) = rest.strip_prefix("</") {
            let e = body.find('>')?;
            self.pos += 2 + e + 1;
            return Some(Tok::End);
        }
        // A start tag: name, attributes, then `>` or `/>`.
        let body = &rest[1..];
        let name_end = body.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(body.len());
        if name_end == 0 {
            return None;
        }
        let name = local(&body[..name_end]).to_string();
        let mut i = name_end;
        let bytes = body.as_bytes();
        let mut attrs = Vec::new();
        loop {
            while i < body.len() && body[i..].starts_with(|c: char| c.is_whitespace()) {
                i += body[i..].chars().next().map_or(1, char::len_utf8);
            }
            match bytes.get(i) {
                None => return None,
                Some(b'>') => {
                    self.pos += 1 + i + 1;
                    return Some(Tok::Start { local: name, attrs });
                }
                Some(b'/') => {
                    let close = body[i + 1..].find('>')?;
                    self.pos += 1 + i + 1 + close + 1;
                    self.pending_end = true;
                    return Some(Tok::Start { local: name, attrs });
                }
                Some(_) => {
                    let a_end =
                        body[i..].find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/').map_or(body.len(), |k| i + k);
                    if a_end == i {
                        return None;
                    }
                    let aname = local(&body[i..a_end]).to_string();
                    i = a_end;
                    while i < body.len() && body[i..].starts_with(|c: char| c.is_whitespace()) {
                        i += body[i..].chars().next().map_or(1, char::len_utf8);
                    }
                    let mut value = String::new();
                    if bytes.get(i) == Some(&b'=') {
                        i += 1;
                        while i < body.len() && body[i..].starts_with(|c: char| c.is_whitespace()) {
                            i += body[i..].chars().next().map_or(1, char::len_utf8);
                        }
                        match bytes.get(i) {
                            Some(&q) if q == b'"' || q == b'\'' => {
                                let close = body[i + 1..].find(q as char)?;
                                value = decode_entities(&body[i + 1..i + 1 + close]);
                                i += close + 2;
                            }
                            Some(_) => {
                                let v_end = body[i..].find(|c: char| c.is_whitespace() || c == '>').map_or(body.len(), |k| i + k);
                                value = decode_entities(&body[i..v_end]);
                                i = v_end;
                            }
                            None => return None,
                        }
                    }
                    attrs.push((aname, value));
                }
            }
        }
    }
}

/// Reads one bdmt_xxx.xml. It follows no reference out of the document and stops after a fixed
/// number of elements. `None` when the document names nothing.
pub fn parse_disc_meta(b: &[u8]) -> Option<DiscMeta> {
    let b = &b[..b.len().min(MAX_META_BYTES)];
    // Text that is not UTF-8 ends the document where it starts.
    let (s, cut) = match std::str::from_utf8(b) {
        Ok(s) => (s, false),
        Err(e) => (std::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or(""), true),
    };
    let mut lx = Lexer { s, pos: 0, pending_end: false };
    let mut m = DiscMeta::default();
    let mut stack: Vec<String> = Vec::new();
    let mut title_num: i64 = 0;
    for _ in 0..20000 {
        let Some(tok) = lx.next() else { break };
        match tok {
            Tok::Start { local: name, attrs } => {
                if stack.len() > 64 {
                    return None;
                }
                if name == "titleName" {
                    title_num = 0;
                    for (k, v) in &attrs {
                        if k == "titleNumber" {
                            title_num = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                stack.push(name);
            }
            Tok::End => {
                if stack.pop().is_none() {
                    break;
                }
            }
            Tok::Text(t) => {
                if cut && lx.pos >= s.len() {
                    break; // the text ran into the bad byte
                }
                let mut text = t.trim();
                if text.is_empty() || stack.is_empty() {
                    continue;
                }
                if text.len() > 512 {
                    let mut k = 512;
                    while !text.is_char_boundary(k) {
                        k -= 1;
                    }
                    text = &text[..k];
                }
                let top = stack[stack.len() - 1].as_str();
                if top == "name" && stack.len() >= 2 && stack[stack.len() - 2] == "title" && m.name.is_empty() {
                    m.name = text.to_string();
                } else if top == "titleName" && title_num > 0 && title_num <= 1000 && m.titles.len() < 1000 {
                    m.titles.insert(title_num as i32, text.to_string());
                }
            }
            Tok::Other => {}
        }
    }
    if m.name.is_empty() && m.titles.is_empty() {
        return None;
    }
    Some(m)
}
