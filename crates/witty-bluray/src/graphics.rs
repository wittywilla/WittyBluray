// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The graphics streams: menus (IG) and subtitles (PG) are made of segments carried in PES
//! packets: palettes (PDS), run-length-coded pictures (ODS), and compositions that place pictures
//! in windows (PCS for subtitles, ICS for menus). The decoders here are shared by `ig` and `pg`.
//!
//! The loaders take a stream reader instead of a disc: a closure `FnOnce(&mut dyn FnMut(&[u8], u64)
//! -> bool) -> Result<()>` that calls its argument with each PES payload of the stream and its
//! 90 kHz time and stops when the argument says `false`: a read of one stream of one clip, with the
//! clip, pid and range already bound, so a decoder can be fed from a disc or from a test's bytes.

use std::collections::HashMap;
use std::ops::{Index, IndexMut};

use crate::transfer::MAX_PICTURE_SIDE;
use crate::{Error, Result};

pub(crate) const SEG_PDS: u8 = 0x14;
pub(crate) const SEG_ODS: u8 = 0x15;
pub(crate) const SEG_PCS: u8 = 0x16;
pub(crate) const SEG_WDS: u8 = 0x17;
pub(crate) const SEG_ICS: u8 = 0x18;
pub(crate) const SEG_END: u8 = 0x80;

/// One graphics segment.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment<'a> {
    pub(crate) typ: u8,
    pub(crate) data: &'a [u8],
}

/// Splits a PES payload into its segments.
pub(crate) fn split_segments(payload: &[u8]) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 3 <= payload.len() {
        let typ = payload[off];
        let l = usize::from(payload[off + 1]) << 8 | usize::from(payload[off + 2]);
        off += 3;
        if off + l > payload.len() {
            break;
        }
        out.push(Segment { typ, data: &payload[off..off + l] });
        off += l;
    }
    out
}

/// One colour, red, green, blue and alpha (straight, not premultiplied).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Rgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha.
    pub a: u8,
}

/// 256 colours. Entries a segment does not set are transparent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette(pub [Rgba; 256]);

impl Default for Palette {
    fn default() -> Self {
        Palette([Rgba::default(); 256])
    }
}

impl Index<usize> for Palette {
    type Output = Rgba;
    fn index(&self, i: usize) -> &Rgba {
        &self.0[i]
    }
}

impl IndexMut<usize> for Palette {
    fn index_mut(&mut self, i: usize) -> &mut Rgba {
        &mut self.0[i]
    }
}

/// How a stream's palette colours convert to RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorMatrix {
    /// Standard definition.
    M601,
    /// High definition.
    M709,
    /// Ultra HD.
    M2020,
}

/// Picks the conversion for graphics on a frame of this height.
pub(crate) fn matrix_for(height: i64) -> ColorMatrix {
    if height >= 2160 {
        ColorMatrix::M2020
    } else if height >= 720 {
        ColorMatrix::M709
    } else {
        ColorMatrix::M601
    }
}

/// Reads a palette definition.
pub(crate) fn parse_pds(data: &[u8], m: ColorMatrix) -> (i64, Palette) {
    let mut p = Palette::default();
    if data.len() < 2 {
        return (0, p);
    }
    let id = i64::from(data[0]);
    let mut off = 2;
    while off + 5 <= data.len() {
        p[usize::from(data[off])] = y_cr_cb_a(data[off + 1], data[off + 2], data[off + 3], data[off + 4], m);
        off += 5;
    }
    (id, p)
}

/// Converts one palette entry.
pub(crate) fn y_cr_cb_a(yb: u8, crb: u8, cbb: u8, a: u8, m: ColorMatrix) -> Rgba {
    let yy = (f64::from(yb) - 16.0) * 255.0 / 219.0;
    let (cr, cb) = (f64::from(crb) - 128.0, f64::from(cbb) - 128.0);
    let (r, g, b) = match m {
        ColorMatrix::M2020 => (
            yy + 1.4746 * cr * 255.0 / 224.0,
            yy - 0.16455 * cb * 255.0 / 224.0 - 0.57135 * cr * 255.0 / 224.0,
            yy + 1.8814 * cb * 255.0 / 224.0,
        ),
        ColorMatrix::M709 => (
            yy + 1.5748 * cr * 255.0 / 224.0,
            yy - 0.1873 * cb * 255.0 / 224.0 - 0.4681 * cr * 255.0 / 224.0,
            yy + 1.8556 * cb * 255.0 / 224.0,
        ),
        ColorMatrix::M601 => (
            yy + 1.402 * cr * 255.0 / 224.0,
            yy - 0.3441 * cb * 255.0 / 224.0 - 0.7141 * cr * 255.0 / 224.0,
            yy + 1.772 * cb * 255.0 / 224.0,
        ),
    };
    Rgba { r: clamp8(r), g: clamp8(g), b: clamp8(b), a }
}

fn clamp8(v: f64) -> u8 {
    if v < 0.0 {
        return 0;
    }
    if v > 255.0 {
        return 255;
    }
    (v + 0.5) as u8
}

/// One run-length-coded picture, as indexes into a palette.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Object {
    /// The object's id.
    pub id: i64,
    /// Width in pixels.
    pub width: i64,
    /// Height in pixels.
    pub height: i64,
    /// `width * height` palette indexes.
    pub pixels: Vec<u8>,
}

/// The most the decoded pictures of one epoch or menu may take. A player's own decoder holds 16 MiB
/// of them for HD and 64 MiB for Ultra HD, so a disc that asks for more plays nowhere; a few bytes
/// of run-length code can stand for a whole 4096 by 4096 picture, and there are 65,536 ids.
pub(crate) const MAX_OBJECT_BYTES: usize = 64 << 20;

/// Puts together pictures that span several ODS segments.
#[derive(Debug, Default)]
pub(crate) struct OdsAssembler {
    id: i64,
    w: i64,
    h: i64,
    want: i64,
    data: Vec<u8>,
    complete: HashMap<i64, Object>,
    /// What `complete` takes, for the limit.
    held: usize,
}

impl OdsAssembler {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The finished pictures by id.
    pub(crate) fn pictures(&self) -> &HashMap<i64, Object> {
        &self.complete
    }

    /// Gives up the finished pictures.
    pub(crate) fn into_pictures(self) -> HashMap<i64, Object> {
        self.complete
    }

    /// Forgets the finished pictures, as at the start of an epoch.
    pub(crate) fn forget(&mut self) {
        self.complete = HashMap::new();
        self.held = 0;
    }

    /// Adds one ODS segment; a finished picture is stored by id, unless the pictures held are
    /// already as many as a disc can have.
    pub(crate) fn feed(&mut self, data: &[u8]) {
        if data.len() < 4 {
            return;
        }
        let id = i64::from(data[0]) << 8 | i64::from(data[1]);
        let flags = data[3];
        if flags & 0x80 != 0 {
            // first fragment
            if data.len() < 11 {
                return;
            }
            self.id = id;
            self.want = i64::from(data[4]) << 16 | i64::from(data[5]) << 8 | i64::from(data[6]);
            self.w = i64::from(data[7]) << 8 | i64::from(data[8]);
            self.h = i64::from(data[9]) << 8 | i64::from(data[10]);
            self.data.clear();
            self.data.extend_from_slice(&data[11..]);
        } else if id == self.id {
            self.data.extend_from_slice(&data[4..]);
        } else {
            return;
        }
        if flags & 0x40 != 0 || self.data.len() as i64 + 4 >= self.want {
            // last fragment
            if self.w > 0 && self.h > 0 && self.w <= 4096 && self.h <= 4096 {
                let old = self.complete.get(&self.id).map_or(0, |o| o.pixels.len());
                let held = self.held - old + (self.w * self.h) as usize;
                if held <= MAX_OBJECT_BYTES
                    && let Ok(pix) = decode_rle(&self.data, self.w, self.h)
                {
                    self.held = held;
                    self.complete.insert(self.id, Object { id: self.id, width: self.w, height: self.h, pixels: pix });
                }
            }
            self.data.clear();
            self.want = 0;
        }
    }
}

/// Expands the picture's run-length code: a non-zero byte is one pixel of that colour; zero starts
/// a code byte whose bits say whether a colour follows (else colour 0) and whether the run length
/// is 6 or 14 bits; a zero code byte ends the line.
pub(crate) fn decode_rle(data: &[u8], w: i64, h: i64) -> Result<Vec<u8>> {
    if !(0..=MAX_PICTURE_SIDE).contains(&w) || !(0..=MAX_PICTURE_SIDE).contains(&h) {
        return Err(Error::other(format!("a picture of {w}x{h} can't be drawn")));
    }
    let mut pix = vec![0u8; (w * h) as usize];
    let (mut x, mut y) = (0i64, 0i64);
    let mut i = 0usize;
    while i < data.len() && y < h {
        let b = data[i];
        i += 1;
        if b != 0 {
            if x < w {
                pix[(y * w + x) as usize] = b;
            }
            x += 1;
            continue;
        }
        if i >= data.len() {
            break;
        }
        let f = data[i];
        i += 1;
        if f == 0 {
            x = 0;
            y += 1;
            continue;
        }
        let mut run = i64::from(f & 0x3f);
        if f & 0x40 != 0 {
            if i >= data.len() {
                break;
            }
            run = run << 8 | i64::from(data[i]);
            i += 1;
        }
        let mut c = 0u8;
        if f & 0x80 != 0 {
            if i >= data.len() {
                break;
            }
            c = data[i];
            i += 1;
        }
        for _ in 0..run {
            if x < w {
                pix[(y * w + x) as usize] = c;
            }
            x += 1;
        }
    }
    if y == 0 && x == 0 {
        return Err(Error::other("empty picture"));
    }
    Ok(pix)
}

/// A rectangle, half-open: `min` is inside, `max` is not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub min_x: i64,
    /// Top edge.
    pub min_y: i64,
    /// Right edge, outside.
    pub max_x: i64,
    /// Bottom edge, outside.
    pub max_y: i64,
}

impl Rect {
    /// A rectangle from two corners, in either order.
    pub fn new(x0: i64, y0: i64, x1: i64, y1: i64) -> Self {
        Self { min_x: x0.min(x1), min_y: y0.min(y1), max_x: x0.max(x1), max_y: y0.max(y1) }
    }

    /// Width.
    pub fn dx(&self) -> i64 {
        self.max_x - self.min_x
    }

    /// Height.
    pub fn dy(&self) -> i64 {
        self.max_y - self.min_y
    }

    /// Whether it holds no pixel.
    pub fn is_empty(&self) -> bool {
        self.min_x >= self.max_x || self.min_y >= self.max_y
    }

    /// The part both share (empty when none).
    pub fn intersect(&self, s: Rect) -> Rect {
        let r = Rect {
            min_x: self.min_x.max(s.min_x),
            min_y: self.min_y.max(s.min_y),
            max_x: self.max_x.min(s.max_x),
            max_y: self.max_y.min(s.max_y),
        };
        if r.is_empty() { Rect::default() } else { r }
    }

    /// The smallest rectangle holding both (an empty one adds nothing).
    pub fn union(&self, s: Rect) -> Rect {
        if self.is_empty() {
            return s;
        }
        if s.is_empty() {
            return *self;
        }
        Rect {
            min_x: self.min_x.min(s.min_x),
            min_y: self.min_y.min(s.min_y),
            max_x: self.max_x.max(s.max_x),
            max_y: self.max_y.max(s.max_y),
        }
    }
}

/// A picture of straight-alpha RGBA pixels, four bytes each, row by row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nrgba {
    /// The picture's bounds.
    pub rect: Rect,
    /// `dx * dy * 4` bytes.
    pub pix: Vec<u8>,
}

impl Nrgba {
    /// A transparent picture of these bounds.
    pub fn new(rect: Rect) -> Self {
        let n = (rect.dx().max(0) * rect.dy().max(0) * 4) as usize;
        Self { rect, pix: vec![0; n] }
    }

    /// The picture as a PNG file; `None` when it is empty or bigger than any frame a disc has.
    pub fn to_png(&self) -> Option<Vec<u8>> {
        crate::session::png::encode(self)
    }

    /// Where pixel (x, y) starts in `pix`.
    pub fn pix_offset(&self, x: i64, y: i64) -> usize {
        ((y - self.rect.min_y) * self.rect.dx() * 4 + (x - self.rect.min_x) * 4) as usize
    }
}

/// Paints an object with a palette into `img` at (x, y), cropped to the object's crop rectangle
/// when `cw > 0`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(img: &mut Nrgba, o: &Object, p: &Palette, x: i64, y: i64, cx: i64, cy: i64, cw: i64, ch: i64) {
    let (mut cx, mut cy, mut cw, mut ch) = (cx, cy, cw, ch);
    if cw <= 0 || ch <= 0 {
        (cx, cy, cw, ch) = (0, 0, o.width, o.height);
    }
    let b = img.rect;
    for j in 0..ch {
        let sy = cy + j;
        let dy = y + j;
        if sy < 0 || sy >= o.height || dy < b.min_y || dy >= b.max_y {
            continue;
        }
        for i in 0..cw {
            let sx = cx + i;
            let dx = x + i;
            if sx < 0 || sx >= o.width || dx < b.min_x || dx >= b.max_x {
                continue;
            }
            let Some(&idx) = o.pixels.get((sy * o.width + sx) as usize) else { continue };
            let c = p[usize::from(idx)];
            if c.a == 0 {
                continue;
            }
            let k = img.pix_offset(dx, dy);
            if c.a == 255 {
                img.pix[k] = c.r;
                img.pix[k + 1] = c.g;
                img.pix[k + 2] = c.b;
                img.pix[k + 3] = 255;
                continue;
            }
            // Blend over what is there (straight alpha).
            let a = u32::from(c.a);
            let ia = 255 - a;
            let da = u32::from(img.pix[k + 3]);
            let out_a = a + da * ia / 255;
            if out_a == 0 {
                continue;
            }
            for (n, v) in [c.r, c.g, c.b].into_iter().enumerate() {
                img.pix[k + n] = ((u32::from(v) * a + u32::from(img.pix[k + n]) * da * ia / 255) / out_a) as u8;
            }
            img.pix[k + 3] = out_a as u8;
        }
    }
}

/// A rectangle of the screen that compositions draw into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Window {
    /// The window's id.
    pub id: i64,
    /// Left edge.
    pub x: i64,
    /// Top edge.
    pub y: i64,
    /// Width.
    pub w: i64,
    /// Height.
    pub h: i64,
}

pub(crate) fn parse_windows(data: &[u8]) -> Vec<Window> {
    if data.is_empty() {
        return Vec::new();
    }
    let n = usize::from(data[0]);
    let mut out = Vec::new();
    let (mut i, mut off) = (0usize, 1usize);
    while i < n && off + 9 <= data.len() {
        let u = |k: usize| i64::from(data[off + k]) << 8 | i64::from(data[off + k + 1]);
        out.push(Window { id: i64::from(data[off]), x: u(1), y: u(3), w: u(5), h: u(7) });
        i += 1;
        off += 9;
    }
    out
}

/// Places an object in a composition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompObject {
    /// The object's id.
    pub object: i64,
    /// The window it is drawn in.
    pub window: i64,
    /// The disc wants it shown even with subtitles off.
    pub forced: bool,
    /// Left edge on the frame.
    pub x: i64,
    /// Top edge on the frame.
    pub y: i64,
    /// Crop left, when `cw > 0`.
    pub cx: i64,
    /// Crop top.
    pub cy: i64,
    /// Crop width (0 = no crop).
    pub cw: i64,
    /// Crop height.
    pub ch: i64,
}

/// Reads one composition object; returns the bytes used.
pub(crate) fn parse_comp_object(data: &[u8]) -> (CompObject, usize) {
    if data.len() < 8 {
        return (CompObject::default(), data.len());
    }
    let u = |k: usize| i64::from(data[k]) << 8 | i64::from(data[k + 1]);
    let mut o =
        CompObject { object: u(0), window: i64::from(data[2]), forced: data[3] & 0x40 != 0, x: u(4), y: u(6), ..CompObject::default() };
    let mut n = 8;
    if data[3] & 0x80 != 0 && data.len() >= 16 {
        (o.cx, o.cy, o.cw, o.ch) = (u(8), u(10), u(12), u(14));
        n = 16;
    }
    (o, n)
}

#[cfg(test)]
mod held_tests {
    use super::*;

    /// Sixteen bytes can say "a picture of 4096 by 4096", and there are 65,536 ids: past what any
    /// disc's pictures take, more aren't kept, and an epoch's start makes room again.
    #[test]
    fn pictures_past_the_decoders_room_are_not_kept() {
        let ods = |id: u16| {
            let mut d = vec![(id >> 8) as u8, id as u8, 0, 0xc0, 0, 0, 8, 0x10, 0, 0x10, 0];
            d.extend_from_slice(&[0, 0]);
            d
        };
        let mut a = OdsAssembler::new();
        for id in 0..200 {
            a.feed(&ods(id));
        }
        assert_eq!(a.pictures().len(), MAX_OBJECT_BYTES / (4096 * 4096));
        a.feed(&ods(0));
        assert!(a.pictures().contains_key(&0), "one sent again replaces itself");
        a.forget();
        a.feed(&ods(150));
        assert!(a.pictures().contains_key(&150), "room again after an epoch starts");
    }
}
