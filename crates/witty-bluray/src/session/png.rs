// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Pictures as PNG, written fast: a menu is drawn when a viewer asks for it.

use crate::graphics::Nrgba;
use crate::transfer::MAX_PICTURE_SIDE;

/// Encodes a picture as PNG; `None` when it is empty or too big to draw.
pub(crate) fn encode(img: &Nrgba) -> Option<Vec<u8>> {
    let (w, h) = (img.rect.dx(), img.rect.dy());
    if w <= 0 || h <= 0 || w > MAX_PICTURE_SIDE || h > MAX_PICTURE_SIDE {
        return None;
    }
    if img.pix.len() != (w * h * 4) as usize {
        return None;
    }
    let mut out = Vec::with_capacity(img.pix.len() / 8 + 256);
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut wr = enc.write_header().ok()?;
    wr.write_image_data(&img.pix).ok()?;
    wr.finish().ok()?;
    Some(out)
}
