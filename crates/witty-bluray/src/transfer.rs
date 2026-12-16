// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Sending what a disc holds to another process: when the engine runs as a helper, the server
//! draws its menus and plays its sounds from what the helper read. `Menu` and `Sounds` keep their
//! pictures and samples in private fields, so they say how to send themselves here (serde: any
//! serde format works; the tests use JSON).
//!
//! The side that decodes may not trust the side that encoded (a helper can be someone's fork), so
//! decoding checks everything drawing or playing would rely on. Anything these checks let through
//! is safe to draw and play.

use std::collections::{BTreeMap, HashMap};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::graphics::{CompObject, Object, Palette, Rgba};
use crate::ig::{Effect, Menu, Page};
use crate::sound::{SoundClip, Sounds};

/// The largest side of a picture drawn. The largest frame a Blu-ray has is 3840x2160.
pub const MAX_PICTURE_SIDE: i64 = 4096;
/// The largest position or size: the format stores them in 16 bits.
pub const MAX_COORDINATE: i64 = 65535;

const PALETTE_BYTES: usize = 256 * 4;

fn usable_seconds(v: f64) -> bool {
    v >= 0.0 && !v.is_infinite() // NaN fails the first test
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EffectWire {
    duration_sec: f64,
    palette: i64,
    objects: Vec<CompObject>,
}

impl<'de> Deserialize<'de> for Effect {
    /// Reads an effect and checks it.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = EffectWire::deserialize(d)?;
        if !usable_seconds(w.duration_sec) {
            return Err(D::Error::custom("a menu effect has an impossible length"));
        }
        for o in &w.objects {
            for v in [o.x, o.y, o.cx, o.cy, o.cw, o.ch] {
                if !(0..=MAX_COORDINATE).contains(&v) {
                    return Err(D::Error::custom("a menu effect has an impossible position"));
                }
            }
        }
        Ok(Effect { duration_sec: w.duration_sec, palette: w.palette, objects: w.objects })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuFieldsOut<'a> {
    width: i64,
    height: i64,
    popup: bool,
    timeout: f64,
    selection_timeout: f64,
    user_timeout: f64,
    pages: &'a [Page],
}

#[derive(Serialize)]
struct MenuWireOut<'a> {
    menu: MenuFieldsOut<'a>,
    /// 256 colours of 4 bytes each.
    palettes: BTreeMap<i64, Vec<u8>>,
    objects: Vec<&'a Object>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MenuFieldsIn {
    width: i64,
    height: i64,
    popup: bool,
    timeout: f64,
    selection_timeout: f64,
    user_timeout: f64,
    pages: Vec<Page>,
}

#[derive(Deserialize)]
struct MenuWireIn {
    menu: MenuFieldsIn,
    palettes: HashMap<i64, Vec<u8>>,
    objects: Vec<Object>,
}

impl Serialize for Menu {
    /// Sends a menu with its palettes and pictures.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut palettes = BTreeMap::new();
        for (id, p) in &self.palettes {
            let mut b = Vec::with_capacity(PALETTE_BYTES);
            for c in &p.0 {
                b.extend_from_slice(&[c.r, c.g, c.b, c.a]);
            }
            palettes.insert(*id, b);
        }
        let mut objects: Vec<&Object> = self.objects.values().collect();
        objects.sort_by_key(|o| o.id);
        MenuWireOut {
            menu: MenuFieldsOut {
                width: self.width,
                height: self.height,
                popup: self.popup,
                timeout: self.timeout,
                selection_timeout: self.selection_timeout,
                user_timeout: self.user_timeout,
                pages: &self.pages,
            },
            palettes,
            objects,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Menu {
    /// Reads a menu and checks it.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = MenuWireIn::deserialize(d)?;
        let f = w.menu;
        if f.width < 0 || f.height < 0 || f.width > MAX_PICTURE_SIDE || f.height > MAX_PICTURE_SIDE {
            return Err(D::Error::custom(format!("a menu of {}x{} can't be drawn", f.width, f.height)));
        }
        if !usable_seconds(f.timeout) || !usable_seconds(f.selection_timeout) || !usable_seconds(f.user_timeout) {
            return Err(D::Error::custom("a menu has an impossible time"));
        }
        let mut palettes = HashMap::with_capacity(w.palettes.len());
        for (id, raw) in w.palettes {
            if raw.len() != PALETTE_BYTES {
                return Err(D::Error::custom(format!("menu palette {id} has the wrong size")));
            }
            let mut p = Palette::default();
            for (i, c) in raw.chunks_exact(4).enumerate() {
                p.0[i] = Rgba { r: c[0], g: c[1], b: c[2], a: c[3] };
            }
            palettes.insert(id, p);
        }
        let mut objects = HashMap::with_capacity(w.objects.len());
        for o in w.objects {
            let ok = o.width > 0
                && o.height > 0
                && o.width <= MAX_PICTURE_SIDE
                && o.height <= MAX_PICTURE_SIDE
                && o.pixels.len() as i64 == o.width * o.height;
            if !ok {
                return Err(D::Error::custom(format!("menu picture {} has the wrong size", o.id)));
            }
            objects.insert(o.id, o);
        }
        Ok(Menu {
            width: f.width,
            height: f.height,
            popup: f.popup,
            timeout: f.timeout,
            selection_timeout: f.selection_timeout,
            user_timeout: f.user_timeout,
            pages: f.pages,
            palettes,
            objects,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct SoundClipWire {
    channels: i64,
    rate: i64,
    offset: i64,
    length: i64,
}

#[derive(Serialize)]
struct SoundsWireOut<'a> {
    clips: Vec<SoundClipWire>,
    data: &'a [u8],
}

#[derive(Deserialize)]
struct SoundsWireIn {
    clips: Vec<SoundClipWire>,
    data: Vec<u8>,
}

impl Serialize for Sounds {
    /// Sends a disc's button sounds.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let clips =
            self.clips.iter().map(|c| SoundClipWire { channels: c.channels, rate: c.rate, offset: c.offset, length: c.length }).collect();
        SoundsWireOut { clips, data: &self.data }.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Sounds {
    /// Reads a disc's button sounds and checks that each lies in their data.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = SoundsWireIn::deserialize(d)?;
        let n = w.data.len() as i64;
        let mut clips = Vec::with_capacity(w.clips.len());
        for (i, c) in w.clips.iter().enumerate() {
            if c.offset < 0 || c.length < 0 || c.offset > n || c.length > n - c.offset {
                return Err(D::Error::custom(format!("button sound {i} lies outside the sound data")));
            }
            clips.push(SoundClip { channels: c.channels, rate: c.rate, offset: c.offset, length: c.length });
        }
        Ok(Sounds::from_parts(clips, w.data))
    }
}
