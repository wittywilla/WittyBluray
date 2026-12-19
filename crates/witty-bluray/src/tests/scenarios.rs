// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Each pattern commercial discs use to hide or vary the feature, built by
//! the synthetic generator and ranked blind: the engine sees only what the files say.

use crate::bytes::ticks45;
use crate::heuristics::{CLASS_INTRO, Flag, RankOptions, Ranking};
use crate::index::{IndexObject, ObjectKind};
use crate::mobj::{Command, MovieObject};
use crate::open::Disc;
use crate::synth::*;

/// A scenario: the disc and the film's clips in order, and what the ranking must say of it.
pub(crate) struct Scenario {
    pub name: &'static str,
    pub build: fn() -> (SynDisc, Vec<String>),
    pub check: fn(&Disc, &Ranking, &[String]),
}

fn want_main(r: &Ranking, want: i32) {
    assert_eq!(r.main, Some(want), "main = {:05}, want {want:05}", crate::tests::Pl(r.main));
}

fn ev(carry: bool, layout: bool, numbered: bool) -> crate::synth::Evidence {
    crate::synth::Evidence { carry, layout, numbered }
}

fn cmd(op: u32, dst: u32, src: u32) -> Command {
    Command { op, dst, src }
}

fn mo(commands: Vec<Command>) -> MovieObject {
    MovieObject { commands, ..Default::default() }
}

fn plain_film() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(1);
    let film = s.film(4, 1500.0, ev(true, true, false));
    s.feature(800, &film);
    s.extras(1);
    (s, film)
}

fn check_plain_film(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 800);
    assert!(r.confidence_label != "low", "confidence {} ({:.2}): {:?}", r.confidence_label, r.confidence, r.why);
    assert!(
        r.decoys.is_empty() && r.editions.is_empty() && r.episodes.is_empty(),
        "decoys {:?} editions {:?} episodes {:?}",
        r.decoys,
        r.editions,
        r.episodes
    );
    assert!(r.chapters.len() == 10 && (r.chapters[9].start - 5400.0).abs() <= 0.01, "chapters: {:?}", r.chapters);
}

fn decoys_clock() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(2);
    let film = s.film(24, 280.0, ev(true, false, false));
    s.folder_like = true;
    s.feature(613, &film);
    s.decoys(&film, 1000, 0, &["permute"]);
    (s, film)
}

fn check_decoys_clock(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 613);
    assert_eq!(r.decoys.len(), 1000, "{} decoys, want 1000", r.decoys.len());
    assert!(r.confidence_label != "low", "confidence {}: {:?}", r.confidence_label, r.why);
    assert!(
        !r.clusters.is_empty() && r.clusters[0].size == 1001 && r.clusters[0].kept == 613 && !r.clusters[0].ambiguous,
        "clusters: {:?}",
        r.clusters
    );
}

fn decoys_layout() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(3);
    let film = s.film(24, 280.0, ev(false, true, false));
    s.feature(77, &film);
    s.decoys(&film, 1000, 0, &["permute"]);
    (s, film)
}

fn names_only() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(19);
    let film = s.film(12, 500.0, ev(false, true, true));
    s.feature(40, &film);
    s.decoys(&film, 200, 100, &["permute"]);
    (s, film)
}

fn check_names_only(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 40);
    let c = r.candidate(40).expect("candidate 40");
    assert!(
        c.continuity <= 0.5 && r.confidence_label != "high",
        "a layout that only repeats the names was taken as evidence: continuity {}, confidence {}",
        c.continuity,
        r.confidence_label
    );
}

fn decoys_numbers() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(4);
    let film = s.film(24, 280.0, ev(false, false, true));
    s.folder_like = true;
    s.feature(941, &film);
    s.decoys(&film, 1000, 0, &["permute"]);
    (s, film)
}

fn check_decoys_numbers(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 941);
    assert!(r.confidence_label != "high", "clip numbers alone should not give high confidence: {:.2} {:?}", r.confidence, r.why);
}

fn decoys_program() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(5);
    let film = s.film(16, 400.0, ev(false, false, false));
    s.folder_like = true;
    // The film is in no natural order by anything but the program.
    let p = s.permuted(&film);
    s.feature(431, &p);
    s.decoys(&film, 500, 0, &["permute"]);
    // First play: a logo, then GPR7 = 400 + 31, then title 1. Title 1 compares GPR7 against every
    // playlist number and plays the match.
    s.add_clip("00003", 10 * SEC, 12.0);
    let items = s.items(&["00003"]);
    s.pl(900, SynPlaylist { items, ..Default::default() });
    let mut title = Vec::new();
    for n in 0..=500u32 {
        title.push(cmd(0x4840_0200, 7, n)); // EQ GPR7, n
        title.push(play(n)); // PLAY_PL n
    }
    s.objs = vec![mo(vec![play(900), move_(7, 400), cmd(0x5040_0003, 7, 31), jump_title(1)]), mo(title)];
    s.first = hdmv(0);
    s.top = hdmv(0);
    s.titles = vec![hdmv(1)];
    (s, film)
}

fn check_decoys_program(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 431);
    assert!(
        r.first_play == Some(431) && r.program.certain.contains(&431),
        "first play {}, certain {:?}",
        crate::tests::Pl(r.first_play),
        r.program.certain
    );
    let c = r.candidate(900);
    assert!(c.is_some_and(|c| c.class == CLASS_INTRO), "the logo: {c:?}");
}

fn decoys_java() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(6);
    let film = s.film(16, 400.0, ev(false, false, false));
    s.folder_like = true;
    let p = s.permuted(&film);
    s.feature(207, &p);
    s.decoys(&film, 300, 0, &["permute"]);
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    s.first = j.clone();
    s.top = j.clone();
    s.titles = vec![j];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), syn_bdjo("00000", &[]));
    s.extra.insert("BDMV/JAR/00000.jar".into(), syn_jar(&["bd://0.PLAYLIST:00207", "hello", "12345"], &[3, 150, 70000]));
    (s, film)
}

fn check_decoys_java(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 207);
    assert!(r.bdj && r.program.kind == "bdj" && r.program.bdj_named == 2 && r.program.bdj_classes == 1, "program: {:?}", r.program);
    let c = r.candidate(207).expect("candidate 207");
    assert!(c.flags.has(Flag::BDJ_TARGET), "flags: {}", c.flags);
}

fn ambiguous() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(7);
    s.folder_like = true;
    for n in ["00100", "00200", "00300"] {
        s.add_clip(n, 10 * SEC, 2400.0);
    }
    // One rising and one falling join each: nothing tells them apart.
    let (a, b) = (s.items(&["00100", "00300", "00200"]), s.items(&["00200", "00100", "00300"]));
    s.pl(10, SynPlaylist { items: a, ..Default::default() });
    s.pl(11, SynPlaylist { items: b, ..Default::default() });
    (s, Vec::new())
}

fn check_ambiguous(_: &Disc, r: &Ranking, _: &[String]) {
    let (a, b) = (r.candidate(10).expect("10"), r.candidate(11).expect("11"));
    assert!(
        a.flags.has(Flag::AMBIGUOUS) && b.flags.has(Flag::AMBIGUOUS) && r.confidence_label == "low",
        "flags {} / {}, confidence {} ({:.2})",
        a.flags,
        b.flags,
        r.confidence_label,
        r.confidence
    );
    assert!(r.clusters.len() == 1 && r.clusters[0].ambiguous, "clusters: {:?}", r.clusters);
    assert!(r.warnings.join(" ").contains("different orders"), "no warning: {:?}", r.warnings);
}

fn decoys_of_every_kind() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(8);
    let film = s.film(18, 330.0, ev(true, true, false));
    s.feature(5, &film);
    s.decoys(&film, 400, 0, &["repeat", "subset", "dust", "missing", "permute"]);
    s.extras(2000);
    (s, film)
}

fn check_decoys_of_every_kind(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 5);
    assert!(r.decoys.len() >= 395, "{} decoys of 400", r.decoys.len());
    for e in &r.editions {
        assert!(e.main, "a decoy was taken for an edition: {e:?}");
    }
}

fn branching() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(9);
    let film = s.film(14, 420.0, ev(false, true, false));
    // The extended cut has three more scenes, laid out among the rest as branching puts them;
    // rebuild the layout in that order.
    let extra = s.free_names(3);
    let mut long: Vec<String> = film[..4].to_vec();
    long.push(extra[0].clone());
    long.extend_from_slice(&film[4..9]);
    long.push(extra[1].clone());
    long.push(extra[2].clone());
    long.extend_from_slice(&film[9..]);
    let mut s2 = new_syn(9);
    for n in &long {
        let dur = s.clips.get(n).map_or(240.0, |c| ticks45(c.end - c.start));
        s2.add_clip(n, 10 * SEC, dur).ep_sec = 10;
    }
    s2.feature(100, &film);
    s2.feature(101, &long);
    s2.decoys(&film, 200, 200, &["permute"]);
    s2.decoys(&long, 200, 400, &["permute"]);
    s2.objs = vec![mo(vec![jump_title(1)]), mo(vec![play(100)]), mo(vec![play(101)])];
    s2.titles = vec![hdmv(1), hdmv(2)];
    (s2, film)
}

fn check_branching(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 100); // first play leads to the theatrical cut
    let got: Vec<i32> = r.editions.iter().map(|e| e.playlist).collect();
    assert_eq!(got, [101, 100], "editions {got:?}, want [101 100]: {:?}", r.editions);
    let (long, short) = (&r.editions[0], &r.editions[1]);
    assert!(long.label == "longest cut" && short.label == "shortest cut" && short.main && !long.main, "labels: {:?}", r.editions);
    assert!(
        (long.own - 720.0).abs() <= 1.0 && short.own == 0.0 && (long.shared - short.duration).abs() <= 1.0,
        "shared and own time: {:?}",
        r.editions
    );
    assert_eq!(r.decoys.len(), 400, "{} decoys, want 400", r.decoys.len());
}

fn multi_angle() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(10);
    let film = s.film(5, 1200.0, ev(false, true, false));
    let c = &s.clips[&film[2]];
    let secs = ticks45(c.end - c.start);
    s.add_clip("00500", 10 * SEC, secs);
    s.feature(1, &film).items[2].angles = vec!["00500".into()];
    s.extras(2);
    (s, film)
}

fn check_multi_angle(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 1);
    let c = r.candidate(1).expect("candidate 1");
    assert!(c.angles == 2 && c.flags.has(Flag::MULTI_ANGLE), "angles: {c:?}");
}

fn tv_disc() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(11);
    let mut eps = Vec::new();
    for (i, l) in [1310.0, 1350.0, 1290.0, 1335.0, 1322.0, 1301.0].into_iter().enumerate() {
        let n = format!("{:05}", 40 + i);
        s.add_clip(&n, 10 * SEC, l).ep_sec = 10;
        eps.push(n);
    }
    for (i, pl) in [14, 10, 15, 11, 13, 12].into_iter().enumerate() {
        let items = s.items(&[eps[i].as_str()]);
        let marks = syn_chapters(&items, 300.0);
        s.pl(pl, SynPlaylist { items, marks, ..Default::default() });
    }
    s.feature(50, &eps);
    s.decoys(&eps, 60, 100, &["permute", "repeat"]);
    s.extras(1);
    (s, eps)
}

fn check_tv_disc(_: &Disc, r: &Ranking, _: &[String]) {
    let got: Vec<i32> = r.episodes.iter().map(|e| e.playlist).collect();
    assert!(got == [14, 10, 15, 11, 13, 12] && r.play_all == Some(50), "episodes {got:?}, play-all {}", crate::tests::Pl(r.play_all));
    assert_eq!(r.play_all_parts.len(), 6, "parts: {:?}", r.play_all_parts);
    let mut at = 0.0;
    for (i, p) in r.play_all_parts.iter().enumerate() {
        assert!(
            p.first_item as usize == i && p.last_item as usize == i && p.episode == Some(got[i]) && (p.start - at).abs() <= 0.01,
            "part {i}: {p:?}"
        );
        at += p.duration;
    }
    assert!(r.episodes[0].chapters >= 4, "episode chapters: {:?}", r.episodes[0]);
}

fn tv_play_all_only() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(12);
    let mut eps = Vec::new();
    for i in 0..5 {
        let n = format!("{:05}", 20 + i);
        s.add_clip(&n, 10 * SEC, 1290.0 + f64::from(i) * 20.0);
        eps.push(n);
    }
    let items = s.items_of(&eps);
    let marks = syn_chapters(&items, 430.0);
    s.pl(3, SynPlaylist { items, marks, ..Default::default() });
    s.extras(100);
    (s, eps)
}

fn check_tv_play_all_only(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 3);
    assert!(
        r.episodes.is_empty()
            && r.play_all_parts.len() == 5
            && r.play_all_parts[4].first_item == 4
            && r.play_all_parts[2].episode.is_none(),
        "episodes {:?} parts {:?}",
        r.episodes,
        r.play_all_parts
    );
}

fn forced_trailers() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(13);
    let film = s.film(3, 1700.0, ev(true, true, false));
    s.feature(1, &film);
    let mut reel = Vec::new();
    for i in 0..16 {
        let n = format!("{:05}", 300 + i);
        s.add_clip(&n, 10 * SEC, 170.0);
        reel.push(n.clone());
        let items = s.items(&[n.as_str()]);
        s.pl(300 + i, SynPlaylist { items, ..Default::default() });
    }
    let items = s.items_of(&reel);
    s.pl(2, SynPlaylist { items, ..Default::default() }); // 45 minutes of trailers in one playlist
    s.objs = vec![mo(vec![play(300), play(301), play(302), jump_title(1)]), mo(vec![play(1)]), mo(vec![play(2)])];
    s.titles = vec![hdmv(1), hdmv(2)];
    (s, film)
}

fn check_forced_trailers(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 1);
    assert!(
        r.first_play == Some(1) && r.title_one == Some(1) && r.confidence_label == "high",
        "first play {}, title one {}, confidence {} {:?}",
        crate::tests::Pl(r.first_play),
        crate::tests::Pl(r.title_one),
        r.confidence_label,
        r.why
    );
    for n in [300, 301, 302] {
        let c = r.candidate(n).expect("trailer");
        assert_eq!(c.class, CLASS_INTRO, "trailer {n} is {}", c.class);
    }
}

fn cut_short() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(14);
    let film = s.film(4, 1500.0, ev(false, true, false));
    s.feature(1, &film);
    s.add_clip("00700", 10 * SEC, 7000.0).size = -1;
    s.add_clip("00701", 10 * SEC, 7100.0).size = -2;
    let cut = s.add_clip("00702", 10 * SEC, 7200.0);
    cut.ep_sec = 10;
    cut.size = i64::from(cut.packets) * 192 / 4;
    for (n, clip) in [(2, "00700"), (3, "00701"), (4, "00702")] {
        let items = s.items(&[clip]);
        s.pl(n, SynPlaylist { items, ..Default::default() });
    }
    (s, film)
}

fn check_cut_short(d: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 1);
    let f = |n: i32| r.candidate(n).expect("candidate").flags;
    assert!(
        f(2).has(Flag::MISSING_CLIP) && f(3).has(Flag::ZERO_SIZE) && f(4).has(Flag::TRUNCATED),
        "flags: {} / {} / {}",
        f(2),
        f(3),
        f(4)
    );
    let kinds: std::collections::BTreeMap<String, f64> = d.consistency().iter().map(|x| (x.kind.clone(), x.playable_sec)).collect();
    assert!(kinds.contains_key("streamMissing"), "no streamMissing in {kinds:?}");
    assert!(kinds.contains_key("streamEmpty"), "no streamEmpty in {kinds:?}");
    let p = kinds["streamShort"];
    assert!((p - 1800.0).abs() <= 20.0, "a quarter of a 7200 s clip should play about 1800 s, got {p:.0}");
    assert_eq!(r.inconsistencies.get("streamShort"), Some(&1), "inconsistencies: {:?}", r.inconsistencies);
}

fn disc_3d() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(15);
    let film = s.film(3, 2000.0, ev(false, true, false));
    s.feature(1, &film).ss = true;
    s.feature(2, &film);
    (s, film)
}

fn check_3d(d: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 2);
    let (c1, c2) = (r.candidate(1).expect("1"), r.candidate(2).expect("2"));
    assert!(
        d.stereo3d && c1.flags.has(Flag::STEREO_3D) && !c2.flags.has(Flag::STEREO_3D) && !r.stereo3d,
        "3D flags: disc {}, 00001 {}, 00002 {}",
        d.stereo3d,
        c1.flags,
        c2.flags
    );
    assert!(c1.video.ends_with("3D"), "video: {:?}", c1.video);
}

fn disc_uhd() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(16);
    s.version = "0300".into();
    let film = s.film(2, 3300.0, ev(false, true, false));
    for n in &film {
        let c = s.clips.get_mut(n).expect("a clip");
        c.coding = 0x24;
        c.format = 8;
        // 100 Mbit/s: over 4 GB a clip, as an Ultra HD film's are.
        c.packets = ((ticks45(c.end - c.start) * 12.5e6) as i64 / 192) as u32;
    }
    let p = s.feature(1, &film);
    p.hdr = 1;
    p.hdr_plus = true;
    let q = s.feature(2, &film[..1]);
    q.hdr = 1;
    q.dv = true;
    (s, film)
}

fn check_uhd(d: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 1);
    let c = r.candidate(1).expect("candidate 1");
    assert!(
        r.uhd && r.hdr == "HDR10+" && c.video == "2160p HEVC HDR10+" && c.flags.has(Flag::UHD | Flag::HDR),
        "UHD {} HDR {:?} video {:?} flags {}",
        r.uhd,
        r.hdr,
        c.video,
        c.flags
    );
    let v = &r.candidate(2).expect("candidate 2").video;
    assert_eq!(v, "2160p HEVC Dolby Vision", "Dolby Vision playlist: {v:?}");
    assert!(c.size >= 8 << 30, "size {}: an 80 GB film's size must not wrap", c.size);
    assert_eq!(d.index.version, "0300", "index version {:?}", d.index.version);
}

fn movie_only() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(17);
    let film = s.film(10, 600.0, ev(true, false, false));
    s.folder_like = true;
    s.feature(800, &film);
    s.decoys(&film, 50, 0, &["permute", "repeat"]);
    s.no_program = true;
    (s, film)
}

fn check_movie_only(d: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 800);
    assert!(
        d.movie_only && r.movie_only && d.damaged.is_empty() && r.program.kind == "none",
        "movie only {}, damaged {:?}, program {:?}",
        d.movie_only,
        d.damaged,
        r.program.kind
    );
}

fn everything() -> (SynDisc, Vec<String>) {
    let mut s = new_syn(18);
    let film = s.film(20, 300.0, ev(true, true, false));
    s.feature(1500, &film);
    s.decoys(&film, 1000, 0, &["permute", "repeat", "subset", "dust", "missing"]);
    s.add_clip("00003", 10 * SEC, 20.0);
    let items = s.items(&["00003"]);
    s.pl(1900, SynPlaylist { items, ..Default::default() });
    s.objs = vec![mo(vec![play(1900), move_(3, 1500), jump_title(1)]), mo(vec![cmd(0x2200_0000, 3, 0)])]; // PLAY_PL GPR3
    s.titles = vec![hdmv(1)];
    (s, film)
}

fn check_everything(_: &Disc, r: &Ranking, _: &[String]) {
    want_main(r, 1500);
    assert!(
        r.confidence_label == "high" && r.first_play == Some(1500),
        "confidence {} ({:.2}), first play {}: {:?}",
        r.confidence_label,
        r.confidence,
        crate::tests::Pl(r.first_play),
        r.why
    );
}

/// Every scenario.
pub(crate) fn scenarios() -> Vec<Scenario> {
    let sc = |name, build, check| Scenario { name, build, check };
    vec![
        sc("a plain film with extras", plain_film, check_plain_film),
        sc("1000 permuted decoys, the clock runs through the film", decoys_clock, check_decoys_clock),
        sc("1000 permuted decoys, only the layout on the disc tells", decoys_layout, |_, r, _| want_main(r, 77)),
        sc("an image laid out in the order of its clips' names gives only the names' evidence", names_only, check_names_only),
        sc("1000 permuted decoys, only the clip numbers tell", decoys_numbers, check_decoys_numbers),
        sc("500 permuted decoys, only the HDMV program tells (a register chosen in first play)", decoys_program, check_decoys_program),
        sc("300 permuted decoys, only the Java program's locator tells", decoys_java, check_decoys_java),
        sc("orders that follow on equally well are called ambiguous, not guessed", ambiguous, check_ambiguous),
        sc(
            "decoys that repeat clips to run longer, shuffled subsets, fake half-second clips, missing clips",
            decoys_of_every_kind,
            check_decoys_of_every_kind,
        ),
        sc("seamless branching: theatrical and extended cuts sharing clips, each with permuted decoys", branching, check_branching),
        sc("a multi-angle film", multi_angle, check_multi_angle),
        sc("a TV disc: episodes in playlists out of order, a play-all, and decoys of it", tv_disc, check_tv_disc),
        sc("a TV disc with only a play-all playlist", tv_play_all_only, check_tv_play_all_only),
        sc("forced trailers before the film, and a trailer reel longer than half of it", forced_trailers, check_forced_trailers),
        sc("missing, empty and cut-short stream files", cut_short, check_cut_short),
        sc("a 3D disc: the 2D playlist and its 3D twin", disc_3d, check_3d),
        sc("an Ultra HD disc: HEVC, HDR10+ and a Dolby Vision layer", disc_uhd, check_uhd),
        sc("a movie-only copy: no index, no movie objects, decoys kept", movie_only, check_movie_only),
        sc(
            "everything at once: two cuts, 1000 decoys of every kind, forced trailers, a register-chosen title",
            everything,
            check_everything,
        ),
    ]
}

/// Builds, opens and ranks one scenario, and checks it and the explanation every pick must have.
fn run(index: usize) {
    let sc = &scenarios()[index];
    let (s, film) = (sc.build)();
    let d = s.open();
    let r = d.analyze(&RankOptions::default());
    eprintln!("\n{}", r.explain());
    (sc.check)(&d, &r, &film);
    if r.main.is_some() {
        let c = r.candidate(r.main).expect("the main candidate");
        assert!(
            !c.evidence.is_empty() && !c.reasons.is_empty() && !r.why.is_empty() && r.confidence > 0.0,
            "no explanation: {:?}, why {:?}",
            c.evidence,
            r.why
        );
        assert!(d.main_playlist().map(|p| p.number) == r.main, "main_playlist disagrees with analyze");
    }
}

macro_rules! scenario_tests {
    ($($name:ident = $i:expr,)*) => {
        $(
            #[test]
            fn $name() {
                run($i);
            }
        )*
    };
}

scenario_tests! {
    synthetic_scenarios_a_plain_film_with_extras = 0,
    synthetic_scenarios_1000_decoys_the_clock_runs_through_the_film = 1,
    synthetic_scenarios_1000_decoys_only_the_layout_tells = 2,
    synthetic_scenarios_image_laid_out_in_the_order_of_the_names = 3,
    synthetic_scenarios_1000_decoys_only_the_clip_numbers_tell = 4,
    synthetic_scenarios_500_decoys_only_the_hdmv_program_tells = 5,
    synthetic_scenarios_300_decoys_only_the_java_locator_tells = 6,
    synthetic_scenarios_ambiguous_orders = 7,
    synthetic_scenarios_decoys_of_every_kind = 8,
    synthetic_scenarios_seamless_branching = 9,
    synthetic_scenarios_a_multi_angle_film = 10,
    synthetic_scenarios_a_tv_disc = 11,
    synthetic_scenarios_a_tv_disc_with_only_a_play_all = 12,
    synthetic_scenarios_forced_trailers = 13,
    synthetic_scenarios_missing_empty_and_cut_short_stream_files = 14,
    synthetic_scenarios_a_3d_disc = 15,
    synthetic_scenarios_an_ultra_hd_disc = 16,
    synthetic_scenarios_a_movie_only_copy = 17,
    synthetic_scenarios_everything_at_once = 18,
}
