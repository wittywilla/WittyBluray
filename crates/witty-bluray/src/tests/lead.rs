// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use crate::clpi::{Clip, EPEntry, EPMap};
use crate::ts::{PACKET_SIZE, scan_lead};

/// One source packet starting a PES packet with a presentation time.
fn ts_pes(pid: u16, pts: u64) -> Vec<u8> {
    let mut p = vec![0u8; PACKET_SIZE];
    p[4] = 0x47;
    p[5] = 0x40 | (pid >> 8) as u8;
    p[6] = pid as u8;
    p[7] = 0x10;
    let h = &mut p[8..];
    h[2] = 1;
    h[3] = 0xe0;
    h[7] = 0x80;
    h[8] = 5;
    h[9] = 0x21 | (((pts >> 30) & 7) as u8) << 1;
    h[10] = (pts >> 22) as u8;
    h[11] = 1 | ((pts >> 15) as u8) << 1;
    h[12] = (pts >> 7) as u8;
    h[13] = 1 | (pts as u8) << 1;
    p
}

#[test]
fn scan_lead_cases() {
    const VIDEO: u16 = 0x1011;
    let cases: Vec<(&str, Vec<Vec<u8>>, f64)> = vec![
        ("sound stored ahead of the picture", vec![ts_pes(VIDEO, 900000), ts_pes(0x1100, 900000 - 22500)], 0.25),
        ("the earliest of several", vec![ts_pes(0x1100, 900000 - 9000), ts_pes(VIDEO, 900000), ts_pes(0x1101, 900000 - 18000)], 0.2),
        ("only the first packet of each stream counts", vec![ts_pes(0x1100, 900000 - 9000), ts_pes(0x1100, 1), ts_pes(VIDEO, 900000)], 0.1),
        ("sound after the picture", vec![ts_pes(VIDEO, 900000), ts_pes(0x1100, 900000 + 1000)], 0.0),
        ("subtitles just ahead", vec![ts_pes(VIDEO, 900000), ts_pes(0x1100, 900000), ts_pes(0x1200, 900000 - 45000)], 0.5),
        ("subtitles long before", vec![ts_pes(VIDEO, 900000), ts_pes(0x1100, 900000), ts_pes(0x1200, 900000 - 180000)], 0.0),
        ("no picture in sight", vec![ts_pes(0x1100, 900000)], 0.0),
    ];
    for (name, pkts, want) in cases {
        let b: Vec<u8> = pkts.concat();
        let got = scan_lead(&b, VIDEO, &[]);
        assert!((got - want).abs() <= 1e-6, "{name}: {got}, want {want}");
    }
}

/// What the demuxer is told to read decides where its clock starts: other streams don't count.
#[test]
fn scan_lead_of_some_streams() {
    const VIDEO: u16 = 0x1011;
    let b = [ts_pes(VIDEO, 900000), ts_pes(0x1100, 900000 - 9000), ts_pes(0x1101, 900000 - 18000)].concat();
    let got = scan_lead(&b, VIDEO, &[VIDEO, 0x1100]);
    assert!((got - 0.1).abs() <= 1e-6, "{got}, want 0.1");
    assert_eq!(scan_lead(&b, VIDEO, &[VIDEO]), 0.0, "the picture alone");
}

#[test]
fn entry_after() {
    let c = Clip {
        ep_maps: vec![EPMap {
            pid: 0x1011,
            entries: vec![
                EPEntry { pts: 100, spn: 10, ..Default::default() },
                EPEntry { pts: 200, spn: 20, ..Default::default() },
                EPEntry { pts: 300, spn: 30, ..Default::default() },
            ],
        }],
        ..Default::default()
    };
    assert_eq!(c.entry_after(0x1011, -1, 150).map(|e| e.spn), Some(20));
    assert_eq!(c.entry_after(0x1011, -1, 200).map(|e| e.spn), Some(30), "exactly on one");
    assert!(c.entry_after(0x1011, -1, 300).is_none(), "nothing comes after the last one");
}
