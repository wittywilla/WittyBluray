// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `limits_test.go`. The Go menu test builds a disc folder and calls `Disc.LoadMenu`; here the
//! same ICS segment goes to `load_menu` through a stream reader, which is all the disc did
//! (the transport-stream and PES layers are the other port's).

use std::collections::HashMap;

use crate::graphics::{CompObject, Object, Palette, SEG_ICS, decode_rle};
use crate::ig::load_menu;
use crate::pg::compose;

/// A menu stream whose one segment says the menu is `w` by `h`.
fn menu_stream(w: u16, h: u16) -> Vec<u8> {
    let mut seg = vec![SEG_ICS, 0, 9];
    seg.extend_from_slice(&[(w >> 8) as u8, w as u8, (h >> 8) as u8, h as u8, 0, 0, 0, 0, 0xc0]);
    seg
}

fn load(w: u16, h: u16) -> crate::Result<crate::ig::Menu> {
    let payload = menu_stream(w, h);
    load_menu(|f| {
        f(&payload, 0);
        Ok(())
    })
}

/// Drawing a page or a transition makes a picture this size: 65535 by 65535 is 17 GB, each time,
/// for a few bytes on a disc.
#[test]
fn crafted_menu_size_is_refused() {
    let e = load(65535, 65535).expect_err("refused");
    assert!(e.to_string().contains("can't be drawn"), "{e}");
    match load(3840, 2160) {
        Err(e) => assert!(!e.to_string().contains("can't be drawn"), "the largest frame a Blu-ray has: {e}"),
        Ok(m) => assert!(m.width == 3840 && m.height == 2160, "{m:?}"),
    }
}

#[test]
fn crafted_picture_sizes_are_refused() {
    assert!(decode_rle(&[], 65535, 65535).is_err(), "a picture bigger than any frame was made room for");
    // A real size: the picture is empty, but the size is not the reason.
    if let Err(e) = decode_rle(&[], 1920, 1080) {
        assert!(!e.to_string().contains("can't be drawn"), "a real size: {e}");
    }
    let mut pics = HashMap::new();
    pics.insert(1, Object { id: 1, width: 2, height: 2, pixels: vec![1, 1, 1, 1] });
    let pal = Palette::default();
    // A crop as big as the format can say, with no window or frame to cut it.
    let big = [CompObject { object: 1, cw: 65535, ch: 65535, ..Default::default() }];
    assert!(compose(&big, &[], &pal, &pics, 0, 0).is_none(), "it made a picture");
    let plain = [CompObject { object: 1, ..Default::default() }];
    assert!(compose(&plain, &[], &pal, &pics, 0, 0).is_some(), "an ordinary picture was refused");
}
