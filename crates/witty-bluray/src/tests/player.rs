// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Go `wittyblurayplayer/synth_test.go` and `session_test.go`: the engine's synthetic discs played
//! through a session. The film the engine picks is the film the window gets, with its cuts and
//! episodes to choose. Go wrote the discs out with the engine's own test and read them back; here
//! the same scenarios are built in this process, written once for the whole test run and opened
//! again from where they were written.

use std::path::Path;
use std::sync::OnceLock;

use witty_disc_session::{Action, CODE_MISSING, Prefs, Presentation, Session, Start};

use super::scenarios::scenarios;
use crate::heuristics::RankOptions;
use crate::open::open;
use crate::session::{MAX_OTHERS, open_session};
use crate::synth::*;

/// One exported disc and its right answer, as the engine lists it.
struct Exported {
    d: SynthDisc,
    path: std::path::PathBuf,
}

fn discs() -> &'static (TempDir, Vec<Exported>) {
    static LIST: OnceLock<(TempDir, Vec<Exported>)> = OnceLock::new();
    LIST.get_or_init(|| {
        let dir = TempDir::new();
        let mut list = Vec::new();
        for sc in scenarios() {
            let Some(&(_, slug, folder, image)) = EXPORTED.iter().find(|x| x.0 == sc.name) else { continue };
            let (s, film) = (sc.build)();
            let s = s.shrink();
            let mut add = |path: &Path, rel: String, is_image: bool| {
                let d = open(path).unwrap_or_else(|e| panic!("{}: {e}", sc.name));
                let r = d.analyze(&RankOptions::default());
                let mut e = SynthDisc {
                    name: sc.name.into(),
                    path: rel,
                    image: is_image,
                    main: r.main,
                    film: film.clone(),
                    play_all: r.play_all,
                    decoys: r.decoys.len() as i32,
                    playlists: d.playlists.len() as i32,
                    chapters: r.chapters.len() as i32,
                    ..Default::default()
                };
                if let Some(pl) = d.playlist(r.main) {
                    e.feature_sec = d.playlist_duration(pl);
                }
                e.editions = r.editions.iter().map(|x| x.playlist).collect();
                e.episodes = r.episodes.iter().map(|x| x.playlist).collect();
                e.play_all_starts = r.play_all_parts.iter().map(|p| p.start).collect();
                list.push(Exported { d: e, path: path.to_path_buf() });
            };
            if folder {
                let p = dir.path().join(slug);
                s.write_folder_at(&p);
                add(&p, slug.to_string(), false);
            }
            if image {
                let img = dir.path().join(format!("{slug}.iso"));
                write_udf_image(&img, "SYNTHETIC", &s.udf_files(false), &UdfOptions::default());
                add(&img, format!("{slug}.iso"), true);
            }
        }
        (dir, list)
    })
}

fn open_synth(name: &str) -> (crate::session::BluraySession, &'static SynthDisc) {
    let e = discs().1.iter().find(|e| e.d.path == name).unwrap_or_else(|| panic!("the engine exported no disc called {name}"));
    let fs = witty_disc_fs::open_path(&e.path).unwrap_or_else(|er| panic!("{}: {er}", e.d.name));
    let s = open_session(fs, false, Prefs::default()).unwrap_or_else(|er| panic!("{}: {er}", e.d.name));
    (s, &e.d)
}

/// Allows for a stream starting at the entry point before a play item's first picture: a fraction of
/// a second per item.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 2.0
}

/// Names the clips a presentation's stream reads, in order.
fn clips_of(p: &Presentation) -> Vec<String> {
    let m = p.media.as_ref().expect("media");
    let mut out: Vec<String> = Vec::new();
    for e in &m.extents {
        let f = &m.files[e[0] as usize];
        let base = f.rsplit(['/', '\\']).next().unwrap_or(f);
        let name = base.rsplit_once('.').map_or(base, |(n, _)| n).to_string();
        if out.last() != Some(&name) {
            out.push(name);
        }
    }
    out
}

#[test]
fn lang3() {
    use crate::session::lang3;
    assert!(lang3("EN") == "eng" && lang3("fra") == "fra" && lang3("xx").is_empty(), "language codes");
}

/// Every exported disc: the guide names the engine's film with its length, cuts and episodes, and
/// choosing the feature plays that playlist's clips in the film's order.
#[test]
fn guide_and_feature_of_every_synthetic_disc() {
    for e in &discs().1 {
        let d = &e.d;
        let name = &d.path;
        let (mut s, _) = open_synth(name);
        assert_eq!(s.info().main, i64::from(d.main), "{name}: info: main");
        let g = s.guide();
        let f = g.feature.as_ref().unwrap_or_else(|| panic!("{name}: no feature"));
        assert!(
            f.title == i64::from(d.main) && near(f.duration, d.feature_sec) && f.chapters == i64::from(d.chapters),
            "{name}: feature {f:?}, want playlist {} of {} s with {} chapters",
            d.main,
            d.feature_sec,
            d.chapters
        );
        assert!(
            !g.why.is_empty() && !g.reasons.is_empty() && !g.level.is_empty() && g.confidence > 0.0 && g.confidence <= 1.0,
            "{name}: why {:?}, reasons {:?}, level {:?}, confidence {}",
            g.why,
            g.reasons,
            g.level,
            g.confidence
        );
        assert!(
            g.decoys == d.decoys && g.others.len() <= MAX_OTHERS && g.others.len() as i32 + g.hidden + 1 == d.playlists,
            "{name}: {} decoys, {} others and {} hidden of {} playlists with {} decoys",
            g.decoys,
            g.others.len(),
            g.hidden,
            d.playlists,
            d.decoys
        );
        assert_eq!(g.versions.len(), d.editions.len(), "{name}: versions {:?}, want {:?}", g.versions, d.editions);
        for (i, v) in g.versions.iter().enumerate() {
            assert!(v.title == i64::from(d.editions[i]) && v.main == (v.title == i64::from(d.main)), "{name}: version {} is {v:?}", i + 1);
        }
        let want = if d.episodes.is_empty() { d.play_all_starts.len() } else { d.episodes.len() };
        assert_eq!(g.episodes.len(), want, "{name}: episodes");
        assert!(
            g.play_all.is_none() == (d.play_all < 0) && g.play_all.as_ref().is_none_or(|p| p.title == i64::from(d.play_all)),
            "{name}: play all {:?}, want playlist {}",
            g.play_all,
            d.play_all
        );

        // The disc starts with something to watch: what its program plays, or the film when its
        // program plays nothing.
        let first = s.start(&Start::Disc);
        assert_ne!(first.kind, "stop", "{name}: the disc starts with nothing: {:?}", first.reason);
        if first.kind == "title" && !first.reason.is_empty() {
            assert_eq!(first.title.as_ref().map(|t| t.ttn), Some(i64::from(d.main)), "{name}: with no program to start it");
        }

        let p = s.choose("feature").unwrap();
        let t = p.title.as_ref().unwrap_or_else(|| panic!("{name}: the feature presents as {p:?}"));
        assert!(p.kind == "title" && t.ttn == i64::from(d.main) && p.media.is_some(), "{name}: the feature presents as {p:?}");
        assert!(
            near(t.duration, d.feature_sec) && t.chapters.len() == d.chapters as usize,
            "{name}: the feature plays {} s with {} chapters, want {} s with {}",
            t.duration,
            t.chapters.len(),
            d.feature_sec,
            d.chapters
        );
        for (i, c) in t.chapters.iter().enumerate() {
            assert!(
                *c >= 0.0 && *c < t.duration && (i == 0 || *c > t.chapters[i - 1]),
                "{name}: chapter {} starts at {c} in a title of {} s",
                i + 1,
                t.duration
            );
        }
        // The stream is the picked playlist's play items, in its order. From a folder the files say
        // which clips those are.
        let pl = s.disc().playlist(d.main).unwrap().clone();
        let m = p.media.as_ref().unwrap();
        assert_eq!(m.segments.len(), pl.items.len(), "{name}: segments for play items");
        if !d.image {
            let want: Vec<String> = pl.items.iter().map(|i| i.clip.clone()).collect();
            assert_eq!(clips_of(&p), want, "{name}: the stream reads clips, the playlist names");
        }
        // A chapter by number starts where the list says it does.
        let n = t.chapters.len();
        if n > 2 {
            let q = s.start(&Start::Title { ttn: i64::from(d.main), chapter: n as i64 });
            let qt = q.title.as_ref().unwrap();
            assert!(
                q.kind == "title" && near(qt.start_sec, t.chapters[n - 1]) && qt.chapter == n as i64,
                "{name}: chapter {n} starts at {} (chapter {})",
                qt.start_sec,
                qt.chapter
            );
        }
        assert!(s.choose("title:99999").is_err(), "{name}: a choice the disc doesn't have was played");
    }
}

/// A disc whose own program plays nothing starts with the film, and says so.
#[test]
fn starts_the_film_when_the_program_plays_nothing() {
    for name in ["simple", "tv", "playall"] {
        let (mut s, d) = open_synth(name);
        let st = s.nav_mut().start();
        assert_eq!(st.kind, crate::StepKind::Stop, "{name}: the scenario's program plays something now; pick another disc for this test");
        let p = s.start(&Start::Disc);
        let t = p.title.as_ref().unwrap_or_else(|| panic!("{name} starts as {p:?}"));
        assert!(
            p.kind == "title" && t.ttn == i64::from(d.main) && !p.reason.is_empty() && near(t.duration, d.feature_sec),
            "{name} starts as {} {t:?} ({:?})",
            p.kind,
            p.reason
        );
        // When the film is over there is nothing more.
        let e = s.do_action(Action { kind: "ended".into(), ..Action::default() });
        assert_eq!(e.kind, "stop", "{name}: after the film");
    }
}

/// A film with two cuts: each is a version, and each plays as its own playlist.
#[test]
fn editions_play() {
    let (mut s, d) = open_synth("editions.iso");
    let g = s.guide();
    for v in &g.versions {
        let p = s.choose(&v.id).unwrap();
        let t = p.title.as_ref().unwrap();
        assert!(p.kind == "title" && t.ttn == v.title && near(t.duration, v.duration), "{}: {p:?}", v.id);
    }
    let (longest, shortest) = (&g.versions[0], g.versions.last().unwrap());
    assert!(longest.duration > shortest.duration && shortest.title == i64::from(d.main), "versions {:?}", g.versions);
}

/// A TV disc: each episode plays its own playlist, in viewing order, and play all the playlist that
/// holds them.
#[test]
fn episodes_play() {
    let (mut s, d) = open_synth("tv");
    let g = s.guide();
    for (i, e) in g.episodes.iter().enumerate() {
        let p = s.choose(&e.id).unwrap();
        let t = p.title.as_ref().unwrap();
        assert!(
            p.kind == "title" && t.ttn == i64::from(d.episodes[i]) && t.start_sec == 0.0,
            "episode {}: {p:?}, want playlist {}",
            i + 1,
            d.episodes[i]
        );
    }
    let p = s.choose("playall").unwrap();
    assert_eq!(p.title.unwrap().ttn, i64::from(d.play_all), "play all");
}

/// A disc with only a play-all playlist: its parts start inside it, where the engine says the
/// episodes begin.
#[test]
fn parts_of_a_play_all_playlist() {
    let (mut s, d) = open_synth("playall");
    let g = s.guide();
    for (i, e) in g.episodes.iter().enumerate() {
        let p = s.choose(&e.id).unwrap();
        let t = p.title.as_ref().unwrap();
        assert!(
            p.kind == "title" && t.ttn == i64::from(d.main) && near(t.start_sec, d.play_all_starts[i]) && near(t.duration, d.feature_sec),
            "part {} presents as playlist {} from {} s, want playlist {} from {} s",
            i + 1,
            t.ttn,
            t.start_sec,
            d.main,
            d.play_all_starts[i]
        );
        if i > 0 {
            assert_eq!(p.media.as_ref().unwrap().start_sec, t.start_sec, "part {}: the stream starts", i + 1);
        }
    }
}

/// The calls a window makes, through the opener a module's routes and a player take: the guide and a
/// choice. (Go's host plumbing, `Handle` with a method name and JSON, is in-process now.)
#[test]
fn opener_answers_guide_and_choose() {
    let e = &discs().1[0];
    let fs = witty_disc_fs::open_path(&e.path).unwrap();
    let mut boxed = (crate::session::opener())(fs, false, Prefs::default()).unwrap();
    assert_eq!(boxed.info().kind, "bluray");
    assert!(boxed.close().is_ok());
    let (mut s, d) = open_synth(&e.d.path);
    let b = serde_json::to_vec(&s.guide()).unwrap();
    let g: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert!(
        g["kind"] == "bluray"
            && g["feature"]["id"] == "feature"
            && g["feature"]["title"] == d.main
            && g["why"].as_str().is_some_and(|w| !w.is_empty()),
        "{}",
        String::from_utf8_lossy(&b)
    );
    let p = s.choose("feature").unwrap();
    assert_eq!(p.kind, "title");
    let err = s.choose("episode:40").unwrap_err();
    assert_eq!(err.code, CODE_MISSING, "a choice that isn't there");
}
