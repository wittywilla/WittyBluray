// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Text subtitles (TextST): unlike the usual picture subtitles these are real text, kept in a clip
//! of their own, drawn by the player from a style table in the disc's fonts. They are rare, and
//! mostly found on discs with many languages. A player that lays text over video only needs the
//! words, the times and the place; fonts are the browser's.

use crate::Result;
use crate::bytes::Rd;
use crate::graphics::{ColorMatrix, Palette, Rgba, split_segments, y_cr_cb_a};

const SEG_DIALOG_STYLE: u8 = 0x81;
const SEG_DIALOG_PRESENTATION: u8 = 0x82;

/// A region style of the dialog style segment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStyle {
    /// The style's id.
    pub id: i64,
    /// The region on the video frame: left.
    pub x: i64,
    /// The region on the video frame: top.
    pub y: i64,
    /// The region's width.
    pub w: i64,
    /// The region's height.
    pub h: i64,
    /// The region's background.
    pub background: Rgba,
    /// The text box, relative to the region: left.
    pub box_x: i64,
    /// The text box: top.
    pub box_y: i64,
    /// The text box: width.
    pub box_w: i64,
    /// The text box: height.
    pub box_h: i64,
    /// 1 = left to right, 2 = right to left, 3 = top to bottom.
    pub flow: i64,
    /// 1 = left, 2 = centre, 3 = right.
    pub h_align: i64,
    /// 1 = top, 2 = middle, 3 = bottom.
    pub v_align: i64,
    /// Space between lines.
    pub line_space: i64,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Outlined.
    pub outline: bool,
    /// Font size.
    pub font_size: i64,
    /// Text colour.
    pub color: Rgba,
    /// Outline colour.
    pub outline_color: Rgba,
    /// Outline weight.
    pub outline_weight: i64,
}

/// One dialog: its words, when, and in what style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextCue {
    /// 45 kHz, in the clip's time base.
    pub start: u32,
    /// 45 kHz, in the clip's time base.
    pub end: u32,
    /// The disc wants it shown even with subtitles off.
    pub forced: bool,
    /// The style.
    pub style: TextStyle,
    /// Lines separated by `\n`.
    pub text: String,
}

/// Reads a text subtitle clip whole (they are small). `read` is the clip's stream reader; see
/// the `graphics` module docs. `char_code` is the stream's character coding from the playlist.
pub fn text_subtitles<R>(read: R, char_code: i64) -> Result<Vec<TextCue>>
where
    R: FnOnce(&mut dyn FnMut(&[u8], u64) -> bool) -> Result<()>,
{
    let mut styles: Vec<TextStyle> = Vec::new();
    let mut palette = Palette::default();
    let mut out: Vec<TextCue> = Vec::new();
    read(&mut |payload: &[u8], _pts: u64| {
        for s in split_segments(payload) {
            match s.typ {
                SEG_DIALOG_STYLE => (styles, palette) = parse_dialog_style(s.data),
                SEG_DIALOG_PRESENTATION => out.extend(parse_dialog(s.data, &styles, &palette, char_code)),
                _ => {}
            }
            if out.len() > 100_000 {
                return false;
            }
        }
        true
    })?;
    Ok(out)
}

/// Reads the style table and the palette after it.
pub(crate) fn parse_dialog_style(b: &[u8]) -> (Vec<TextStyle>, Palette) {
    let mut r = Rd::new(b);
    let mut pal = Palette::default();
    let (nr, nu) = (i64::from(r.u8(2)), i64::from(r.u8(3)));
    let mut p: i64 = 4;
    struct Raw {
        s: TextStyle,
        bg: u8,
        fg: u8,
        ol: u8,
    }
    let mut rs: Vec<Raw> = Vec::new();
    let mut i = 0;
    while i < nr && !r.failed() {
        let f = r.u8(p + 24);
        let s = TextStyle {
            id: i64::from(r.u8(p)),
            x: i64::from(r.u16(p + 1)),
            y: i64::from(r.u16(p + 3)),
            w: i64::from(r.u16(p + 5)),
            h: i64::from(r.u16(p + 7)),
            box_x: i64::from(r.u16(p + 11)),
            box_y: i64::from(r.u16(p + 13)),
            box_w: i64::from(r.u16(p + 15)),
            box_h: i64::from(r.u16(p + 17)),
            flow: i64::from(r.u8(p + 19)),
            h_align: i64::from(r.u8(p + 20)),
            v_align: i64::from(r.u8(p + 21)),
            line_space: i64::from(r.u8(p + 22)),
            bold: f & 1 != 0,
            italic: f & 2 != 0,
            outline: f & 4 != 0,
            font_size: i64::from(r.u8(p + 25)),
            outline_weight: i64::from(r.u8(p + 28)),
            ..TextStyle::default()
        };
        rs.push(Raw { s, bg: r.u8(p + 9), fg: r.u8(p + 26), ol: r.u8(p + 27) });
        i += 1;
        p += 29;
    }
    p += nu * 15; // viewer-selectable style changes: the browser sizes text itself
    let l = i64::from(r.u16(p));
    if r.failed() || p + 2 + l > b.len() as i64 {
        return (Vec::new(), pal);
    }
    read_palette(&b[(p + 2) as usize..(p + 2 + l) as usize], &mut pal);
    let out = rs
        .into_iter()
        .map(|mut x| {
            x.s.background = pal[usize::from(x.bg)];
            x.s.color = pal[usize::from(x.fg)];
            x.s.outline_color = pal[usize::from(x.ol)];
            x.s
        })
        .collect();
    (out, pal)
}

/// Fills palette entries (id, Y, Cr, Cb, alpha).
fn read_palette(b: &[u8], pal: &mut Palette) {
    let mut off = 0;
    while off + 5 <= b.len() {
        pal[usize::from(b[off])] = y_cr_cb_a(b[off + 1], b[off + 2], b[off + 3], b[off + 4], ColorMatrix::M709);
        off += 5;
    }
}

/// Reads a dialog presentation segment: one or two regions of text.
pub(crate) fn parse_dialog(b: &[u8], styles: &[TextStyle], pal: &Palette, char_code: i64) -> Vec<TextCue> {
    let mut r = Rd::new(b);
    // 33 bits at 90 kHz; the engine keeps 45 kHz.
    fn ts(r: &mut Rd<'_>, o: i64) -> u32 {
        ((u64::from(r.u8(o) & 1) << 32 | u64::from(r.u32(o + 1))) / 2) as u32
    }
    let (start, end) = (ts(&mut r, 0), ts(&mut r, 5));
    let mut p: i64 = 10;
    if r.u8(p) & 0x80 != 0 {
        let l = i64::from(r.u16(p + 1));
        if p + 3 + l <= b.len() as i64 {
            // The palette the dialog carries is read, but cues take their colours from their
            // styles, so nothing downstream uses it.
            let mut up = *pal;
            read_palette(&b[(p + 3) as usize..(p + 3 + l) as usize], &mut up);
        }
        p += 2 + l;
    }
    p += 1;
    let n = i64::from(r.u8(p));
    p += 1;
    let mut out = Vec::new();
    let mut i = 0;
    while i < n && i < 2 && !r.failed() {
        let f = r.u8(p);
        let id = i64::from(r.u8(p + 1));
        let l = i64::from(r.u16(p + 2));
        p += 4;
        if p + l > b.len() as i64 {
            break;
        }
        let mut c = TextCue {
            start,
            end,
            forced: f & 0x40 != 0,
            text: inline_text(&b[p as usize..(p + l) as usize], char_code),
            ..TextCue::default()
        };
        for s in styles {
            if s.id == id {
                c.style = *s;
            }
        }
        out.push(c);
        p += l;
        i += 1;
    }
    out
}

/// Takes the words out of a region's inline elements: strings and line breaks. Font changes
/// inside a line are not kept.
fn inline_text(b: &[u8], char_code: i64) -> String {
    let mut sb = String::new();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] != 0x1b {
            i += 1;
            continue;
        }
        if i + 3 > b.len() {
            break;
        }
        let (typ, l) = (b[i + 1], usize::from(b[i + 2]));
        i += 3;
        if typ == 0x0a {
            sb.push('\n');
        }
        if i + l > b.len() {
            break;
        }
        if typ == 0x01 {
            sb.push_str(&decode_text(&b[i..i + l], char_code));
        }
        i += l;
    }
    sb
}

/// Converts a string of the disc's character coding: 1 = UTF-8, 2 = UTF-16. The legacy Asian
/// codings need tables this engine does not carry; their bytes are dropped rather than shown as
/// nonsense.
pub(crate) fn decode_text(b: &[u8], char_code: i64) -> String {
    match char_code {
        0 | 1 => {
            let mut s = String::new();
            for chunk in b.utf8_chunks() {
                s.push_str(chunk.valid());
            }
            s
        }
        2 => {
            let u: Vec<u16> = b.chunks_exact(2).map(|p| u16::from(p[0]) << 8 | u16::from(p[1])).collect();
            char::decode_utf16(u).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
        }
        _ => String::new(),
    }
}

impl crate::open::Disc {
    /// Reads the text subtitle stream `pid` of a clip; `char_code` is the stream's character
    /// coding from the playlist.
    pub fn text_subtitles(&self, clip: &str, pid: u16, char_code: i64) -> Result<Vec<TextCue>> {
        if self.clip(clip).is_none() {
            return Err(crate::Error::other(format!("clip {clip}: no clip information")));
        }
        text_subtitles(|f| self.read_pid(clip, pid, 0, 0, f), char_code)
    }
}
