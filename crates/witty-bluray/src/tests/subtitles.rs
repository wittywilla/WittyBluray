// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! BLU-031 and BIM-227: a disc whose film carries a picture subtitle stream. The session finds its
//! pictures in a window of the film, with the times they show on the playlist's clock, which ones are
//! forced, and each picture as a PNG a player asks for.

use witty_disc_session::{Prefs, Session, Start};

use crate::session::open_session;
use crate::synth::*;

fn film_with_subtitles(sets: &[PgSet]) -> crate::synth::TempDisc {
    let mut f = new_fx(
        &hdmv_title(0),
        &hdmv_title(0),
        &[hdmv_title(0)],
        &[crate::mobj::MovieObject { commands: vec![play(1)], ..Default::default() }],
    );
    f.clip("00001", 2.0, 0).stream_bytes("00001", pg_stream(0x1200, sets));
    f.pl(1, &FxPlaylist { items: vec![whole("00001", 2.0, &[])], ..Default::default() });
    f.open()
}

#[test]
fn a_films_picture_subtitles_come_with_their_times_and_pictures() {
    // The clip's clock starts at 1 s (SEC): a set at SEC + 10 s shows 10 s into the film.
    let at = |sec: u32| SEC + sec * SEC;
    let td = film_with_subtitles(&[
        PgSet { pts: at(10), show: true, forced: false },
        PgSet { pts: at(12), show: false, forced: false },
        PgSet { pts: at(20), show: true, forced: true },
        PgSet { pts: at(23), show: false, forced: false },
        PgSet { pts: at(90), show: true, forced: false },
        PgSet { pts: at(92), show: false, forced: false },
    ]);
    let mut s = open_session(witty_disc_fs::open_path(td.dir.path()).expect("a disc folder"), false, Prefs::default()).expect("a session");
    let p = s.start(&Start::Item { ttn: 1, item: 0 });
    assert_eq!(p.kind, "title", "{p:?}");
    let ev = s.subtitles(1, 0, 0.0, 60.0).expect("the window reads");
    assert_eq!(ev.len(), 2, "two pictures in the first minute: {ev:?}");
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(ev[0].start, 10.0) && near(ev[0].end, 12.0) && !ev[0].forced, "{:?}", ev[0]);
    assert!(near(ev[1].start, 20.0) && near(ev[1].end, 23.0) && ev[1].forced, "{:?}", ev[1]);
    assert_eq!((ev[0].x, ev[0].y, ev[0].w, ev[0].h), (100, 900, 4, 2));
    for e in &ev {
        let png = s.sub_pic(&e.pic).expect("its picture");
        assert_eq!(&png[..4], b"\x89PNG");
    }
    // A later window has only its own picture; one past the film's end has none.
    let late = s.subtitles(1, 0, 80.0, 100.0).unwrap();
    assert!(late.len() == 1 && near(late[0].start, 90.0), "{late:?}");
    assert!(s.subtitles(1, 0, 200.0, 260.0).unwrap().is_empty());
    // A stream the playlist doesn't have, and a picture never handed out, give nothing.
    assert!(s.subtitles(1, 5, 0.0, 60.0).unwrap().is_empty());
    assert!(s.sub_pic("00001-1200-0-9").is_none());
    s.close().unwrap();
}
