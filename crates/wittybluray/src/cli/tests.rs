// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The command line on synthetic discs: what each command prints.

use super::{COMMANDS, hms, is_command, key_code, number, run_with, usage};
use witty_bluray::synth::{self, SynPlaylist, TempDir, hdmv, new_syn, play};
use witty_bluray::{IndexObject, MovieObject, ObjectKind};

const SEC: u32 = 45000;

/// Runs a command; its exit code, what it printed and what it said on the error output.
fn go(cmd: &str, args: &[&str]) -> (u8, String, String) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_with(cmd, &args, &mut out, &mut err);
    (code, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

fn path(d: &TempDir) -> String {
    d.path().display().to_string()
}

/// A disc whose first play is playlist 1 with a menu over it; button 1 plays playlist 2, which has none.
fn menu_disc() -> TempDir {
    let mut s = new_syn(3);
    s.add_clip("00001", 10 * SEC, 60.0);
    s.add_clip("00002", 10 * SEC, 60.0);
    let mut it = s.item("00001");
    it.ig = true;
    s.pl(1, SynPlaylist { items: vec![it], ..Default::default() });
    let items = s.items(&["00002"]);
    s.pl(2, SynPlaylist { items, ..Default::default() });
    s.objs = vec![MovieObject { commands: vec![play(1)], ..Default::default() }];
    s.first = hdmv(0);
    s.top = hdmv(0);
    s.titles = vec![hdmv(0)];
    let s = s.shrink();
    let dir = s.write_folder();
    std::fs::write(dir.path().join("BDMV/STREAM/00001.m2ts"), synth::ig_menu_stream(0x1400, 2)).expect("a stream");
    dir
}

#[test]
fn version_and_usage() {
    let (code, out, _) = go("version", &[]);
    assert_eq!((code, out), (0, format!("wittybluray {}\n", env!("CARGO_PKG_VERSION"))));
    for v in ["--version", "-v"] {
        assert_eq!(go(v, &[]).0, 0);
    }
    let (code, out, err) = go("nonsense", &[]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with("wittybluray ") && err.contains("inspect Blu-ray images and BDMV folders"), "{err}");
    for c in COMMANDS.iter().filter(|c| !c.starts_with('-') && **c != "version") {
        assert!(err.contains(&format!("wittybluray {c}")), "the usage names {c}");
    }
    assert!(is_command("rank") && !is_command("serve") && !is_command(""));
    assert_eq!(usage(), err);
}

#[test]
fn arguments_are_checked() {
    let (code, _, err) = go("info", &[]);
    assert_eq!(code, 2);
    assert_eq!(err, "usage: bluray info|rank|playlist|menu|walk|render|bdj <image-or-folder> [args]\n");
    let missing = std::env::temp_dir().join("wittybluray-no-such-disc.iso").display().to_string();
    let (code, out, err) = go("info", &[&missing]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(!err.is_empty());
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let d = path(&dir);
    for (cmd, said) in [
        ("menu", "usage: bluray menu <image-or-folder> <playlist>\n"),
        ("playlist", "usage: bluray playlist <image-or-folder> <number>\n"),
        ("render", "usage: bluray render <image-or-folder> <out-dir>\n"),
    ] {
        assert_eq!(go(cmd, &[&d]), (2, String::new(), said.to_string()), "{cmd}");
    }
}

#[test]
fn small_helpers() {
    assert_eq!((number(" 12"), number("-4"), number("+7")), (Ok(12), Ok(-4), Ok(7)));
    assert_eq!(number("4x"), Err("not a number: \"4x\"".into()));
    assert_eq!((hms(0.0), hms(3599.6), hms(3725.0)), ("0:00:00".into(), "1:00:00".into(), "1:02:05".into()));
    assert_eq!((key_code("enter"), key_code("7"), key_code("blue"), key_code("x")), (Some(10), Some(55), Some(406), None));
}

#[test]
fn info_lists_the_disc() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let (code, out, err) = go("info", &[&path(&dir)]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with("label=\""), "{out}");
    for want in [
        " video-format=",
        "first play: HDMV object 0 (movie)",
        "top menu:   HDMV object 0 (movie)",
        "title 1: HDMV object 1 (movie) access=0",
        "movie objects: 2",
        "  object 0: 1 commands",
        "playlists: ",
        "  00800: ",
        "  <- main feature",
        "      item 0: clip ",
        "        video     PID 0x1011 H.264",
        "clips: ",
        " packets (",
        ", app-type=",
    ] {
        assert!(out.contains(want), "no {want:?} in\n{out}");
    }
    // A playlist's items are cut short unless one is asked for by number.
    assert!(out.contains("      ... 5 more items"), "{out}");
    let (code, full, _) = go("playlist", &[&path(&dir), "800"]);
    assert_eq!(code, 0);
    assert!(
        full.contains("      item 5: clip ") && !full.contains("more items") && full.contains("      mark 0: type 1 item 0 at 0:"),
        "{full}"
    );
    let (code, out, err) = go("playlist", &[&path(&dir), "5000"]);
    assert_eq!((code, out.as_str(), err.as_str()), (1, "", "no such playlist\n"));
}

#[test]
fn rank_in_words_and_as_json() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let (code, out, err) = go("rank", &[&path(&dir)]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.contains("800"), "{out}");
    assert!(out.contains("chapter  1  "), "{out}");
    // No libbluray is built in or installed for a test: the answer says so.
    assert!(out.contains("second opinion: none: "), "{out}");
    let (code, json, err) = go("rank", &[&path(&dir), "json"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let v: serde_json::Value = serde_json::from_str(&json).expect("json");
    assert_eq!(v["ranking"]["main"], 800);
    assert!(v["ranking"]["candidates"].as_array().is_some_and(|c| !c.is_empty()));
    assert_eq!(v["libbluray"]["available"], false);
    assert!(v["libblurayNote"].as_str().is_some_and(|n| !n.is_empty()));
    assert!(json.starts_with("{\n  \"ranking\": {"), "indented by two spaces: {json:.40}");
    assert!(json.ends_with("}\n"));
}

#[test]
fn rank_asks_only_the_libbluray_it_is_told_of() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let (_, out, _) = go("rank", &[&path(&dir)]);
    assert!(out.contains("second opinion: none: libbluray: not asked: name the helper program with --libbluray <helper>"), "{out}");
    // A file that is no program: the ranking is the engine's own, and says why.
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("helper");
    std::fs::write(&file, "not a program").unwrap();
    let (code, json, err) = go("rank", &[&path(&dir), "json", "--libbluray", &file.to_string_lossy()]);
    assert_eq!((code, err.as_str()), (0, ""));
    let v: serde_json::Value = serde_json::from_str(&json).expect("json");
    assert_eq!(v["ranking"]["main"], 800);
    assert_eq!(v["libbluray"]["available"], false);
    assert!(v["libblurayNote"].as_str().is_some_and(|n| n.contains("couldn't be started")), "{}", v["libblurayNote"]);
}

#[test]
fn a_menu_is_described_walked_and_drawn() {
    let dir = menu_disc();
    let d = path(&dir);
    let (code, out, err) = go("menu", &[&d, "1"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.starts_with("menu of playlist 00001: IG PID 0x1400 in clip 00001, 1920x1080, always on, 1 pages, 2 pictures, 1 palettes\n"),
        "{out}"
    );
    assert!(out.contains("page 0: default selected 1, default activated 65535, palette 0, animation rate 0, 2 button groups"), "{out}");
    assert!(out.contains("  group 0 button 1 at (100,50) 2x2 up=-1 down=-1 left=2 right=2 [shown]"), "{out}");
    assert!(out.contains("      0: PLAY_PL"), "{out}");
    let (code, out, _) = go("menu", &[&d, "2"]);
    assert_eq!((code, out.as_str()), (0, "the playlist has no menu stream\n"));
    assert_eq!(go("menu", &[&d, "9"]), (1, String::new(), "no such playlist\n".into()));

    // Inserting the disc shows the menu; pressing its first button plays the next playlist.
    let (code, out, _) = go("walk", &[&d]);
    assert_eq!(code, 0);
    assert!(out.starts_with(" 0: play playlist 00001 from item 0 with menu (IG PID 0x1400) [first play]\n"), "{out}");
    assert!(out.contains("    menu: 1920x1080, 1 pages, 2 pictures; page 0 has 2 buttons, default 1\n"), "{out}");
    assert!(out.contains("      button 1 at (100,50) 2x2: 1 commands  PLAY_PL"), "{out}");
    assert!(!out.contains("press button"), "{out}");
    let (code, out, _) = go("walk", &[&d, "1"]);
    assert_eq!(code, 0);
    assert!(out.contains("    press button 1\n 1: play playlist 00002 from item 0"), "{out}");
    let (code, out, _) = go("walk", &[&d, "9"]);
    assert_eq!(code, 1);
    assert!(out.ends_with("    no button 9 on this page\n"), "{out}");

    let pics = TempDir::new();
    let target = pics.path().join("out");
    let (code, out, err) = go("render", &[&d, &target.display().to_string()]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, "wrote page0-selected1.png\nwrote page0-normal.png\n");
    for f in ["page0-selected1.png", "page0-normal.png"] {
        let b = std::fs::read(target.join(f)).expect(f);
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n", "{f}");
    }
}

#[test]
fn render_says_when_a_disc_has_no_menu() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    let out = TempDir::new();
    let (code, said, err) = go("render", &[&path(&dir), &out.path().join("x").display().to_string()]);
    assert_eq!((code, said.as_str()), (1, ""));
    assert!(err.starts_with("the disc never reaches a menu: "), "{err}");
}

#[test]
fn bdj_titles_are_read_without_running_anything() {
    let (s, _) = synth::small_disc(5);
    let dir = s.write_folder();
    assert_eq!(go("bdj", &[&path(&dir)]), (0, "this disc has no BD-J titles\n".into(), String::new()));

    let mut s = new_syn(6);
    s.add_clip("00001", 10 * SEC, 60.0);
    let items = s.items(&["00001"]);
    s.pl(1, SynPlaylist { items, ..Default::default() });
    let j = IndexObject { kind: ObjectKind::Bdj, bdj_name: "00000".into(), ..Default::default() };
    s.first = j.clone();
    s.top = j.clone();
    s.titles = vec![j];
    s.extra.insert("BDMV/BDJO/00000.bdjo".into(), synth::syn_bdjo("00000", &[1]));
    s.extra.insert("BDMV/JAR/00000.jar".into(), synth::syn_jar(&["bd://0.PLAYLIST:00001"], &[1]));
    let dir = s.shrink().write_folder();
    let (code, out, err) = go("bdj", &[&path(&dir)]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.starts_with("object 00000: version 0200, 1 applications, playlists [1] (all=false, autostart=false), menu call masked=false\n"),
        "{out}"
    );
    assert!(out.contains("  app 7fff0001-4000 control=1 jar=00000 class=com.example.Menu params=[]\n"), "{out}");
    assert!(out.contains(" classes in the disc's JAR files\n"), "{out}");
    // No seconds, nothing is run, so nothing else is said.
    assert!(!out.contains("running object"), "{out}");
}

#[test]
fn the_synthetic_menu_stream_is_a_stream() {
    // A guard for the builder itself: whole source packets with sync bytes, the first starting a PES.
    let b = synth::ig_menu_stream(0x1400, 2);
    assert!(b.len().is_multiple_of(192) && b.len() >= 192);
    assert!(b.chunks(192).all(|p| p[4] == 0x47));
    assert_eq!(b[5] & 0x40, 0x40);
}

/// BLU-067: with Java, `bdj <disc> <seconds> <picture> <key...>` runs the first title's applications,
/// presses the keys, says what they drew and saves the last picture. Skips without a Java, unless
/// WMS_REQUIRE_JAVA says it must run. A test run isn't a package, so WITTYBLURAY_JAVA says which Java.
#[test]
fn bdj_runs_the_java_titles_with_a_real_java() {
    if let Err(e) = witty_bluray::bdj::Java::find(&super::own_java()) {
        assert!(std::env::var_os("WMS_REQUIRE_JAVA").is_none_or(|v| v.is_empty()), "this test must run here: {e}");
        eprintln!("no Java on this machine: {e}");
        return;
    }
    let jar = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../bdj/testdata/00000.jar")).expect("the test application");
    let files = synth::bdj_disc_files(jar, synth::bdjo("t.TestXlet", &["hello world"]));
    let dir = synth::write_disc(&files);
    let out = TempDir::new();
    let png = out.path().join("last.png").display().to_string();
    let (code, said, err) = go("bdj", &[&path(&dir), "4", &png, "enter"]);
    // Where Java may not run, asking by hand is refused too, and says so.
    if !witty_bluray::bdj::here().on {
        assert!(code != 0 && said.contains(witty_bluray::bdj::CANT_RUN), "{code} {said}{err}");
        return;
    }
    assert_eq!((code, err.as_str()), (0, ""), "{said}");
    assert!(said.contains("running object 00000 with "), "{said}");
    assert!(said.contains("  pressing enter\n"), "{said}");
    assert!(said.contains(" pictures drawn\n") && !said.contains("\n0 pictures drawn"), "{said}");
    assert!(said.contains(&format!("the last picture is in {png}")), "{said}");
    assert_eq!(&std::fs::read(&png).unwrap()[..4], b"\x89PNG");
    // A key the remote doesn't have is said, and the run goes on.
    let (code, said, _) = go("bdj", &[&path(&dir), "1", "-", "nosuchkey"]);
    assert!(code == 0 && said.contains("no key called"), "{said}");
}
