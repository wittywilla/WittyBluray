// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `transfer_test.go`. The Go tests send through gob; these send through JSON, which exercises
//! the same serde impls any other format would.

use std::collections::HashMap;

use crate::graphics::{CompObject, Object, Palette, Rgba, Window};
use crate::ig::{Bog, Button, Effect, EffectSequence, Menu, NO_BUTTON, Page, StateImages};
use crate::mobj::Command;
use crate::sound::{NO_SOUND, SoundClip, Sounds};

pub(super) fn test_menu() -> Menu {
    let mut p = Palette::default();
    p[1] = Rgba { r: 10, g: 20, b: 30, a: 255 };
    p[2] = Rgba { r: 40, g: 50, b: 60, a: 128 };
    let pix = |w: usize, h: usize, c: u8| vec![c; w * h];
    let mut palettes = HashMap::new();
    palettes.insert(0, p);
    let mut objects = HashMap::new();
    objects.insert(7, Object { id: 7, width: 8, height: 4, pixels: pix(8, 4, 1) });
    objects.insert(8, Object { id: 8, width: 8, height: 4, pixels: pix(8, 4, 2) });
    Menu {
        width: 64,
        height: 48,
        popup: true,
        timeout: 1.5,
        selection_timeout: 2.5,
        user_timeout: 3.5,
        palettes,
        objects,
        pages: vec![Page {
            id: 3,
            default_selected: 1,
            default_activated: NO_BUTTON,
            animation_rate: 2,
            r#in: EffectSequence {
                windows: vec![Window { id: 1, x: 2, y: 3, w: 40, h: 30 }],
                effects: vec![Effect {
                    duration_sec: 0.5,
                    palette: 0,
                    objects: vec![CompObject { object: 7, window: 1, forced: true, x: 4, y: 5, cx: 1, cy: 1, cw: 4, ch: 2 }],
                }],
            },
            bogs: vec![Bog {
                default_valid: 1,
                buttons: vec![Button {
                    id: 1,
                    numeric_select: NO_BUTTON,
                    x: 10,
                    y: 20,
                    up: NO_BUTTON,
                    down: NO_BUTTON,
                    left: NO_BUTTON,
                    right: NO_BUTTON,
                    normal: StateImages { start: 7, end: 7, repeat: false },
                    selected: StateImages { start: 8, end: 8, repeat: false },
                    activated: StateImages { start: NO_BUTTON, end: NO_BUTTON, repeat: false },
                    selected_sound: 1,
                    activated_sound: NO_SOUND,
                    commands: vec![Command { op: 1, dst: 2, src: 3 }],
                    ..Button::default()
                }],
            }],
            ..Page::default()
        }],
    }
}

fn via_wire<T: serde::Serialize + serde::de::DeserializeOwned>(v: &T) -> Result<T, serde_json::Error> {
    let b = serde_json::to_vec(v).expect("encode");
    serde_json::from_slice(&b)
}

/// A menu drawn from what arrived is the menu drawn from what was read.
#[test]
fn menu_travels() {
    let m = test_menu();
    let got = via_wire(&m).unwrap();
    assert!(
        got.width == 64 && got.popup && got.user_timeout == 3.5 && got.pages.len() == 1 && got.objects() == 2 && got.palettes() == 1,
        "{got:?}"
    );
    let (page, got_page) = (&m.pages[0], &got.pages[0]);
    let none = HashMap::new();
    let buttons = page.visible(&none, &none);
    let got_buttons = got_page.visible(&none, &none);
    assert!(buttons.len() == 1 && got_buttons.len() == 1, "{} and {} buttons", buttons.len(), got_buttons.len());
    assert_eq!(m.render(page, &buttons, 1).pix, got.render(got_page, &got_buttons, 1).pix, "the page draws differently");
    assert_eq!(m.draw_effect(&page.r#in, 0).pix, got.draw_effect(&got_page.r#in, 0).pix, "the effect draws differently");
    assert_eq!(m.rect(buttons[0]), got.rect(got_buttons[0]), "the button is somewhere else");
    let b = got_page.button(1).expect("button 1");
    assert!(b.commands.len() == 1 && b.commands[0] == Command { op: 1, dst: 2, src: 3 }, "the button's commands: {b:?}");
}

/// What drawing relies on is checked as it arrives, since a fork sends what it likes.
#[test]
fn bad_menus_are_refused() {
    type Spoil = fn(&mut Menu);
    let cases: [(&str, Spoil); 10] = [
        ("too few pixels", |m| m.objects.get_mut(&7).unwrap().pixels.truncate(3)),
        ("too many pixels", |m| m.objects.get_mut(&7).unwrap().pixels.push(0)),
        ("negative size", |m| {
            let o = m.objects.get_mut(&7).unwrap();
            (o.width, o.height) = (-8, -4);
        }),
        ("huge picture", |m| {
            let o = m.objects.get_mut(&7).unwrap();
            (o.width, o.height) = (1 << 16, 1);
        }),
        ("huge frame", |m| (m.width, m.height) = (1 << 20, 1 << 20)),
        ("negative frame", |m| m.width = -1),
        ("negative crop", |m| m.pages[0].r#in.effects[0].objects[0].cw = -1),
        ("endless crop", |m| m.pages[0].r#in.effects[0].objects[0].ch = 1 << 30),
        ("negative time", |m| m.timeout = -1.0),
        ("negative effect", |m| m.pages[0].r#in.effects[0].duration_sec = -1.0),
    ];
    for (name, spoil) in cases {
        let mut m = test_menu();
        spoil(&mut m);
        assert!(via_wire(&m).is_err(), "{name}: accepted");
    }
}

#[test]
fn sounds_travel() {
    let data = vec![0, 0, 1, 2, 3, 4, 0];
    let s = Sounds::from_parts(vec![SoundClip { channels: 2, rate: 48000, offset: 2, length: 4 }], data.clone());
    let got = via_wire(&s).unwrap();
    let a = s.wav(0);
    let b = got.wav(0);
    assert!(b.is_some() && a == b, "{b:x?}, want {a:x?}");
    let bad = [(-1, 1), (1, -1), (6, 2), (i64::MAX, 1), (1, i64::MAX)];
    for (offset, length) in bad {
        let s = Sounds::from_parts(vec![SoundClip { offset, length, ..SoundClip::default() }], data.clone());
        assert!(via_wire(&s).is_err(), "a clip at {offset} of {length} bytes was accepted");
    }
}
