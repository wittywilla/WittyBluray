// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The program's own commands, for a person at a terminal: `wittybluray info <disc>` and so on.
//! Without one the program is the module, started by a host. A command reads nothing but the
//! disc, and what it prints holds no video or artwork, so it is safe to attach to a bug report. Encrypted discs are
//! refused: nothing here decrypts anything.
//!
//! Every command is a function of its arguments and two writers ([`run_with`]), so it is tested without a
//! subprocess.
//!
//! `rank` asks a libbluray for a second opinion when it is told where one is (`--libbluray <helper>`): nothing
//! searches for one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use witty_bluray::bdj::{self, Java};
use witty_bluray::ig::{Menu, NO_BUTTON};
use witty_bluray::libbluray::{self, Cap, link::Said};
use witty_bluray::vm::{RegisterOptions, Registers, decode};
use witty_bluray::{BDJObject, Disc, IndexObject, Nav, NavOptions, ObjectKind, Playlist, Step, StepKind, Stream};

/// The commands the program answers besides being a module.
pub const COMMANDS: &[&str] = &["info", "rank", "playlist", "menu", "walk", "render", "bdj", "version", "--version", "-v"];

/// What the program says when it is run with no command it knows of.
pub fn usage() -> String {
    format!(
        "wittybluray {v}: inspect Blu-ray images and BDMV folders

  wittybluray info      <disc>            titles, the disc's program, playlists, clips and streams
  wittybluray rank      <disc> [json] [--libbluray <helper>]  which playlist is the feature and why: every playlist scored, editions, episodes, chapters, what disagrees; with a libbluray's second opinion
  wittybluray playlist  <disc> <number>   every item, stream and chapter of one playlist
  wittybluray menu      <disc> <playlist>   a playlist's menu: pages, buttons and every command
  wittybluray walk      <disc> [button...] simulate inserting the disc, then pressing menu buttons by id
  wittybluray render    <disc> <out-dir>  save the first menu's pages as PNG files
  wittybluray bdj       <disc> [seconds [picture.png [key...]]]  BD-J titles and what their code needs; with the package's Java, run them

<disc> is an .iso/.img image, or a folder that contains BDMV. Encrypted (AACS) discs are refused.
",
        v = env!("CARGO_PKG_VERSION")
    )
}

/// The Java the `bdj` command runs: the package's own, and no other. The tests aren't a package, and name theirs.
fn own_java() -> witty_bluray::Result<Java> {
    #[cfg(test)]
    return Java::for_test(&witty_bluray::synth::test_java());
    #[cfg(not(test))]
    Java::bundled()
}

/// Whether an argument is one of the commands.
pub fn is_command(arg: &str) -> bool {
    COMMANDS.contains(&arg)
}

/// Runs a command with its arguments on the real standard output and error.
pub fn run(cmd: &str, args: &[String]) -> ExitCode {
    let code = run_with(cmd, args, &mut std::io::stdout().lock(), &mut std::io::stderr().lock());
    ExitCode::from(code)
}

/// Runs a command, writing to `out` and `err`; the exit code is the program's. `args` are what follows the command.
pub fn run_with(cmd: &str, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut c = Cli { out, err };
    match cmd {
        "version" | "--version" | "-v" => {
            let _ = writeln!(c.out, "wittybluray {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "info" | "rank" | "playlist" | "menu" | "walk" | "render" | "bdj" => c.bluray(cmd, args),
        _ => {
            let _ = write!(c.err, "{}", usage());
            2
        }
    }
}

struct Cli<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
}

/// Prints a line to a command's output.
macro_rules! say {
    ($c:expr) => {{ let _ = writeln!($c.out); }};
    ($c:expr, $($a:tt)*) => {{ let _ = writeln!($c.out, $($a)*); }};
}

/// Prints to a command's output, with no line end.
macro_rules! put {
    ($c:expr, $($a:tt)*) => {{ let _ = write!($c.out, $($a)*); }};
}

/// Prints a line to a command's error output.
macro_rules! warn {
    ($c:expr, $($a:tt)*) => {{ let _ = writeln!($c.err, $($a)*); }};
}

/// A number a command was given, or what is wrong with it.
fn number(a: &str) -> Result<i64, String> {
    a.trim().parse().map_err(|_| format!("not a number: {a:?}"))
}

/// Seconds as hours, minutes and seconds, rounded to the second.
fn hms(sec: f64) -> String {
    let s = (sec + 0.5) as i64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn obj_name(o: &IndexObject) -> String {
    match o.kind {
        ObjectKind::Hdmv => format!("HDMV object {} ({})", o.movie_object, if o.interactive { "interactive" } else { "movie" }),
        ObjectKind::Bdj => format!("BD-J {:?}", o.bdj_name),
        ObjectKind::None => "none".to_string(),
    }
}

fn count_chapters(pl: &Playlist) -> usize {
    pl.marks.iter().filter(|m| m.type_ == 1).count()
}

/// The button a direction names, -1 for none.
fn nb(id: i64) -> i64 {
    if id == NO_BUTTON { -1 } else { id }
}

impl Cli<'_> {
    fn bluray(&mut self, cmd: &str, args: &[String]) -> u8 {
        if args.is_empty() {
            warn!(self, "usage: bluray info|rank|playlist|menu|walk|render|bdj <image-or-folder> [args]");
            return 2;
        }
        let d = match witty_bluray::open(&args[0]) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                warn!(self, "{e}");
                return 1;
            }
        };
        let code = self.disc_command(cmd, &d, &args[1..]);
        let _ = d.close();
        code
    }

    fn disc_command(&mut self, cmd: &str, d: &Arc<Disc>, rest: &[String]) -> u8 {
        match cmd {
            "info" => self.info(d),
            "rank" => {
                let lib = rest.iter().position(|a| a == "--libbluray").map(|i| rest.get(i + 1).cloned().unwrap_or_default());
                self.rank(d, rest.iter().any(|a| a == "json"), lib.as_deref())
            }
            "menu" => {
                let Some(a) = rest.first() else {
                    warn!(self, "usage: bluray menu <image-or-folder> <playlist>");
                    return 2;
                };
                match number(a) {
                    Ok(n) => self.menu(d, n),
                    Err(e) => {
                        warn!(self, "{e}");
                        2
                    }
                }
            }
            "walk" => match rest.iter().map(|a| number(a)).collect::<Result<Vec<_>, _>>() {
                Ok(presses) => self.walk(d, &presses),
                Err(e) => {
                    warn!(self, "{e}");
                    2
                }
            },
            "bdj" => {
                // bluray bdj <disc> [seconds] [picture.png] [key...]: without seconds, nothing runs. "-" names
                // no picture, for pressing keys without saving one.
                let secs = match rest.first().map_or(Ok(0), |a| number(a)) {
                    Ok(n) => n,
                    Err(e) => {
                        warn!(self, "{e}");
                        return 2;
                    }
                };
                let out = rest.get(1).filter(|a| a.as_str() != "-").cloned().unwrap_or_default();
                let keys: Vec<String> = rest.iter().skip(2).cloned().collect();
                self.bdj_info(d, secs, &out, &keys)
            }
            "render" => {
                let Some(dir) = rest.first() else {
                    warn!(self, "usage: bluray render <image-or-folder> <out-dir>");
                    return 2;
                };
                self.render(d, dir)
            }
            "playlist" => {
                let Some(a) = rest.first() else {
                    warn!(self, "usage: bluray playlist <image-or-folder> <number>");
                    return 2;
                };
                let n = match number(a) {
                    Ok(n) => i32::try_from(n).unwrap_or(i32::MAX),
                    Err(e) => {
                        warn!(self, "{e}");
                        return 2;
                    }
                };
                let Some(pl) = d.playlist(n).cloned() else {
                    warn!(self, "no such playlist");
                    return 1;
                };
                self.print_playlist(d, &pl, true);
                0
            }
            _ => {
                warn!(self, "unknown bluray subcommand {cmd}");
                2
            }
        }
    }

    fn info(&mut self, d: &Arc<Disc>) -> u8 {
        let ix = &d.index;
        let source = d.source.as_ref().map(|s| s.describe()).unwrap_or_default();
        say!(
            self,
            "label={:?} source={} index={} video-format={} frame-rate={}",
            d.label,
            source,
            ix.version,
            ix.video_format,
            ix.frame_rate
        );
        let mut flags: Vec<String> = Vec::new();
        if d.encrypted {
            flags.push("ENCRYPTED (AACS): playback refused".into());
        }
        if d.stereo3d {
            flags.push("3D".into());
        }
        if d.bdj {
            flags.push("uses BD-J (Java) menus".into());
        }
        if d.aacs_folder && !d.encrypted {
            flags.push("has an AACS folder, streams are clear".into());
        }
        if d.bd_plus {
            flags.push("BD+ (not run; some of the picture may be damaged)".into());
        }
        if d.recording {
            flags.push("recording: clips listed as playlists".into());
        }
        if !d.damaged.is_empty() {
            flags.push(format!("unreadable: {}", d.damaged.join(" ")));
        }
        if !flags.is_empty() {
            say!(self, "flags: {}", flags.join(", "));
        }
        say!(self, "first play: {}", obj_name(&ix.first_play));
        say!(self, "top menu:   {}", obj_name(&ix.top_menu));
        for t in &ix.titles {
            say!(self, "title {}: {} access={}", t.number, obj_name(&t.object), t.access);
        }
        say!(self, "movie objects: {}", d.movie_objects.len());
        for (i, m) in d.movie_objects.iter().enumerate() {
            put!(self, "  object {i}: {} commands", m.commands.len());
            if m.resume_intention {
                put!(self, " resume");
            }
            if m.menu_call_mask {
                put!(self, " menu-call-masked");
            }
            if m.title_search_mask {
                put!(self, " title-search-masked");
            }
            say!(self);
            for (pc, c) in m.commands.iter().enumerate() {
                say!(self, "    {pc:3}: {}", decode(*c));
            }
        }
        let main = d.main_playlist().map(|p| p.number);
        say!(self, "playlists: {}", d.playlists.len());
        for (n, pl) in &d.playlists {
            let mark = if Some(*n) == main { "  <- main feature" } else { "" };
            say!(self, "  {n:05}: {}, {} items, {} chapters{mark}", hms(d.playlist_duration(pl)), pl.items.len(), count_chapters(pl));
            self.print_playlist(d, pl, false);
        }
        say!(self, "clips: {}", d.clips.len());
        for (n, c) in &d.clips {
            put!(
                self,
                "  {n}: {}, {} packets ({:.1} MB), app-type={}",
                hms(c.duration()),
                c.packets,
                c.size() as f64 / 1e6,
                c.application_type
            );
            for m in &c.ep_maps {
                put!(self, ", {} entry points for PID {:#x}", m.entries.len(), m.pid);
            }
            say!(self);
            for p in &c.programs {
                for s in &p.streams {
                    put!(self, "     PID {:#x} {}", s.pid, Stream { coding: s.coding, ..Stream::default() }.coding_name());
                    if !s.lang.is_empty() {
                        put!(self, " [{}]", s.lang);
                    }
                    say!(self);
                }
            }
        }
        0
    }

    fn print_playlist(&mut self, _d: &Disc, pl: &Playlist, full: bool) {
        for (i, it) in pl.items.iter().enumerate() {
            put!(
                self,
                "      item {i}: clip {} {}..{} ({})",
                it.clip,
                hms(f64::from(it.in_) / 45000.0),
                hms(f64::from(it.out) / 45000.0),
                hms(it.duration())
            );
            if it.angles.len() > 1 {
                put!(self, " {} angles", it.angles.len());
            }
            if it.still_mode != 0 {
                put!(self, " still={}/{}s", it.still_mode, it.still_time);
            }
            put!(self, " cc={}", it.connection_condition);
            say!(self);
            // Past the first, a short listing shows one more item and says how many there are.
            if !full && i == 1 {
                say!(self, "      ... {} more items", pl.items.len() - 1);
                break;
            }
            for grp in [&it.video, &it.audio, &it.pg, &it.ig, &it.sec_audio, &it.sec_video] {
                for s in grp.iter() {
                    let wher = if s.entry_type != 1 { format!(" via sub-path {}", s.sub_path) } else { String::new() };
                    let lang = if s.lang.is_empty() { String::new() } else { format!(" [{}]", s.lang) };
                    say!(self, "        {:<9} PID {:#x} {}{lang}{wher}", s.kind, s.pid, s.coding_name());
                }
            }
        }
        for (i, sp) in pl.sub_paths.iter().enumerate() {
            put!(self, "      sub-path {i}: type {}, {} items", sp.type_, sp.items.len());
            for it in &sp.items {
                put!(self, " [clip {} {}..{}]", it.clip, hms(f64::from(it.in_) / 45000.0), hms(f64::from(it.out) / 45000.0));
            }
            say!(self);
        }
        if full {
            for (i, m) in pl.marks.iter().enumerate() {
                say!(self, "      mark {i}: type {} item {} at {}", m.type_, m.item, hms(f64::from(m.time) / 45000.0));
            }
        }
    }

    fn rank(&mut self, d: &Arc<Disc>, as_json: bool, lib: Option<&str>) -> u8 {
        let (r, note, cap) = second_opinion(d, lib);
        if as_json {
            #[derive(serde::Serialize)]
            #[serde(rename_all = "camelCase")]
            struct Out<'a> {
                ranking: &'a witty_bluray::Ranking,
                #[serde(skip_serializing_if = "<[witty_bluray::Inconsistency]>::is_empty")]
                consistency: &'a [witty_bluray::Inconsistency],
                #[serde(skip_serializing_if = "<[String]>::is_empty")]
                from_backup: &'a [String],
                #[serde(skip_serializing_if = "<[String]>::is_empty")]
                notes: &'a [String],
                libbluray: &'a Cap,
                #[serde(skip_serializing_if = "str::is_empty")]
                libbluray_note: &'a str,
            }
            let out = Out {
                ranking: &r,
                consistency: d.consistency(),
                from_backup: &d.from_backup,
                notes: &d.notes,
                libbluray: &cap,
                libbluray_note: &note,
            };
            return match serde_json::to_string_pretty(&out) {
                Ok(s) => {
                    say!(self, "{s}");
                    0
                }
                Err(e) => {
                    warn!(self, "{e}");
                    1
                }
            };
        }
        put!(self, "{}", r.explain());
        for c in &r.chapters {
            say!(self, "chapter {:2}  {}  ({})  item {}, clip {}", c.number, hms(c.start), hms(c.duration), c.item, c.clip);
        }
        for n in &d.from_backup {
            say!(self, "read from BACKUP: {n}");
        }
        for n in &d.notes {
            say!(self, "note: {n}");
        }
        let cons = d.consistency();
        for (i, x) in cons.iter().enumerate() {
            if i >= 40 {
                say!(self, "... and {} more inconsistencies", cons.len() - i);
                break;
            }
            say!(self, "{}: {}", x.severity, x.what);
        }
        if let Some(so) = &r.second_opinion {
            match so.main {
                Some(m) => put!(self, "second opinion: {} picks {m:05}", so.source),
                None => put!(self, "second opinion: {} picks none", so.source),
            }
            if so.agrees_on_main {
                put!(self, " (the same feature)");
            }
            say!(self);
            for x in &so.disagreements {
                let wher = x.playlist.map_or_else(|| "disc".to_string(), |n| format!("playlist {n:05}"));
                say!(self, "  {wher} {}: here {}, there {} {}", x.field, x.ours, x.theirs, x.note);
            }
        } else {
            say!(self, "second opinion: none: {note}");
        }
        0
    }

    /// Loads the menu of a play step, if it has one.
    fn menu_of(d: &Disc, st: &Step) -> witty_bluray::Result<Option<Menu>> {
        if !st.menu {
            return Ok(None);
        }
        let Some(pl) = &st.playlist else { return Ok(None) };
        let (clip, limit) = if st.ig_clip.is_empty() {
            // In-mux menus come at the start of the clip.
            (pl.items.get(st.item).map(|i| i.clip.clone()).unwrap_or_default(), 200_000)
        } else {
            (st.ig_clip.clone(), 0)
        };
        d.load_menu(&clip, st.ig_pid, limit).map(Some)
    }

    fn menu(&mut self, d: &Arc<Disc>, playlist: i64) -> u8 {
        let pl = i32::try_from(playlist).ok().and_then(|n| d.playlist(n)).filter(|p| !p.items.is_empty()).cloned();
        let Some(pl) = pl else {
            warn!(self, "no such playlist");
            return 1;
        };
        let it = &pl.items[0];
        let Some(ig) = it.ig.first() else {
            say!(self, "the playlist has no menu stream");
            return 0;
        };
        let (mut clip, mut limit) = (it.clip.clone(), 200_000u32);
        if ig.entry_type != 1
            && let Some(sp) = pl.sub_paths.get(ig.sub_path)
            && let Some(first) = sp.items.first()
        {
            (clip, limit) = (first.clip.clone(), 0);
        }
        let m = match d.load_menu(&clip, ig.pid, limit) {
            Ok(m) => m,
            Err(e) => {
                warn!(self, "{e}");
                return 1;
            }
        };
        let kind = if m.popup { "pop-up" } else { "always on" };
        say!(
            self,
            "menu of playlist {playlist:05}: IG PID {:#x} in clip {clip}, {}x{}, {kind}, {} pages, {} pictures, {} palettes",
            ig.pid,
            m.width,
            m.height,
            m.pages.len(),
            m.objects(),
            m.palettes()
        );
        if m.timeout > 0.0 || m.selection_timeout > 0.0 || m.user_timeout > 0.0 {
            say!(self, "  timeouts: composition {:.1}s, selection {:.1}s, user {:.1}s", m.timeout, m.selection_timeout, m.user_timeout);
        }
        for p in &m.pages {
            say!(
                self,
                "page {}: default selected {}, default activated {}, palette {}, animation rate {}, {} button groups",
                p.id,
                p.default_selected,
                p.default_activated,
                p.palette,
                p.animation_rate,
                p.bogs.len()
            );
            for (gi, g) in p.bogs.iter().enumerate() {
                for b in &g.buttons {
                    let r = m.rect(b);
                    put!(
                        self,
                        "  group {gi} button {} at ({},{}) {}x{} up={} down={} left={} right={}",
                        b.id,
                        r.min_x,
                        r.min_y,
                        r.dx(),
                        r.dy(),
                        nb(b.up),
                        nb(b.down),
                        nb(b.left),
                        nb(b.right)
                    );
                    if b.id == g.default_valid {
                        put!(self, " [shown]");
                    }
                    if b.auto_action {
                        put!(self, " [auto]");
                    }
                    let n = b.selected.frames();
                    if n > 1 {
                        put!(self, " [{n}-frame highlight]");
                    }
                    say!(self);
                    for (i, c) in b.commands.iter().enumerate() {
                        say!(self, "      {i:2}: {}", decode(*c));
                    }
                }
            }
        }
        0
    }

    fn walk(&mut self, d: &Arc<Disc>, presses: &[i64]) -> u8 {
        let mut presses = presses.to_vec();
        let mut nav = Nav::new(d.clone(), NavOptions::default());
        let mut st = nav.start();
        for hop in 0..40 {
            say!(self, "{hop:2}: {}", describe(&st));
            if st.kind != StepKind::Play {
                return 0;
            }
            let menu = match Self::menu_of(d, &st) {
                Ok(m) => m,
                Err(e) => {
                    say!(self, "    menu: {e}");
                    None
                }
            };
            let Some(menu) = menu.filter(|m| !m.pages.is_empty()) else {
                st = nav.playlist_ended();
                continue;
            };
            let page = &menu.pages[0];
            let none = HashMap::new();
            let buttons = page.visible(&none, &none);
            say!(
                self,
                "    menu: {}x{}, {} pages, {} pictures; page {} has {} buttons, default {}",
                menu.width,
                menu.height,
                menu.pages.len(),
                menu.objects(),
                page.id,
                buttons.len(),
                page.default_selected
            );
            for b in &buttons {
                let r = menu.rect(b);
                put!(self, "      button {} at ({},{}) {}x{}: {} commands", b.id, r.min_x, r.min_y, r.dx(), r.dy(), b.commands.len());
                let n = b.selected.frames();
                if n > 1 {
                    put!(self, " ({n}-frame highlight)");
                }
                for (i, c) in b.commands.iter().enumerate() {
                    if i < 4 {
                        put!(self, "  {};", decode(*c));
                    }
                }
                say!(self);
            }
            if presses.is_empty() {
                return 0;
            }
            let want = presses.remove(0);
            let Some(pressed) = buttons.iter().rev().find(|b| b.id == want) else {
                say!(self, "    no button {want} on this page");
                return 1;
            };
            say!(self, "    press button {want}");
            st = nav.press_button(&pressed.commands);
            if st.kind == StepKind::Stay {
                if let Some(bp) = st.effects.as_ref().and_then(|fx| fx.button_page.as_ref()) {
                    say!(self, "    -> page {} button {}", bp.page, bp.button);
                }
                return 0;
            }
        }
        0
    }

    fn render(&mut self, d: &Arc<Disc>, out_dir: &str) -> u8 {
        let mut nav = Nav::new(d.clone(), NavOptions::default());
        let mut st = nav.start();
        let mut hop = 0;
        while hop < 20 && st.kind == StepKind::Play && !st.menu {
            st = nav.playlist_ended();
            hop += 1;
        }
        if st.kind != StepKind::Play || !st.menu {
            warn!(self, "the disc never reaches a menu: {}", describe(&st));
            return 1;
        }
        let menu = match Self::menu_of(d, &st) {
            Ok(Some(m)) => m,
            Ok(None) => return 1,
            Err(e) => {
                warn!(self, "{e}");
                return 1;
            }
        };
        if let Err(e) = std::fs::create_dir_all(out_dir) {
            warn!(self, "{e}");
            return 1;
        }
        for page in &menu.pages {
            let none = HashMap::new();
            let buttons = page.visible(&none, &none);
            for sel in [page.default_selected, NO_BUTTON] {
                let img = menu.render(page, &buttons, sel);
                let name =
                    if sel != NO_BUTTON { format!("page{}-selected{sel}.png", page.id) } else { format!("page{}-normal.png", page.id) };
                let Some(png) = img.to_png() else {
                    warn!(self, "{name}: nothing to draw ({}x{})", menu.width, menu.height);
                    return 1;
                };
                if let Err(e) = std::fs::write(Path::new(out_dir).join(&name), png) {
                    warn!(self, "{e}");
                    return 1;
                }
                say!(self, "wrote {name}");
            }
        }
        0
    }

    /// The Java library classes the disc's JARs name.
    fn jdk_names(d: &Disc, jars: &BTreeSet<String>) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for j in jars {
            let Ok(b) = d.read_program_file(&format!("JAR/{j}.jar"), 256 << 20) else { continue };
            let Ok(names) = bdj::jdk_classes(&b) else { continue };
            for n in names {
                if seen.insert(n.clone()) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// Reports a disc's BD-J titles and whether the runtime has what their code links against; with Java on the
    /// machine it also runs the first title's applications for some seconds, pressing any keys named, and saves
    /// what they draw. Its output is what a bug report about a BD-J disc needs, and it holds no disc content.
    fn bdj_info(&mut self, d: &Arc<Disc>, seconds: i64, out: &str, keys: &[String]) -> u8 {
        let mut names: BTreeSet<String> = BTreeSet::new();
        let mut add = |o: &IndexObject| {
            if o.kind == ObjectKind::Bdj {
                names.insert(o.bdj_name.clone());
            }
        };
        add(&d.index.first_play);
        add(&d.index.top_menu);
        for t in &d.index.titles {
            add(&t.object);
        }
        if names.is_empty() {
            say!(self, "this disc has no BD-J titles");
            return 0;
        }
        let mut jars: BTreeSet<String> = BTreeSet::new();
        let mut first: Option<BDJObject> = None;
        for n in &names {
            let o = match d.bdj_object(n) {
                Ok(o) => o,
                Err(e) => {
                    say!(self, "object {n}: {e}");
                    continue;
                }
            };
            say!(
                self,
                "object {n}: version {}, {} applications, playlists {:?} (all={}, autostart={}), menu call masked={}",
                o.version,
                o.apps.len(),
                o.playlists,
                o.access_to_all,
                o.autostart_first,
                o.menu_call_mask
            );
            for a in &o.apps {
                say!(
                    self,
                    "  app {:x}-{:x} control={} jar={} class={} params={:?}",
                    a.org,
                    a.id,
                    a.control,
                    a.base_dir,
                    a.initial_class,
                    a.params
                );
                jars.insert(a.base_dir.clone());
            }
            for c in &o.cache {
                if !c.dir {
                    jars.insert(c.name.clone());
                }
            }
            if first.is_none() {
                first = Some(o);
            }
        }
        // What the disc's code needs and the runtime lacks.
        let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut total = 0;
        for j in &jars {
            let b = match d.read_program_file(&format!("JAR/{j}.jar"), 256 << 20) {
                Ok(b) => b,
                Err(e) => {
                    say!(self, "jar {j}: {e}");
                    continue;
                }
            };
            match bdj::missing_classes(&b) {
                Ok((m, n)) => {
                    total += n;
                    for (k, v) in m {
                        missing.entry(k).or_default().extend(v);
                    }
                }
                Err(e) => say!(self, "jar {j}: {e}"),
            }
        }
        say!(self, "{total} classes in the disc's JAR files");
        if missing.is_empty() {
            say!(self, "every platform class they name is in the runtime");
        } else {
            say!(self, "{} platform classes they name are not in the runtime:", missing.len());
            for (k, v) in &missing {
                say!(self, "  {k} (used by {} classes)", v.len());
            }
        }
        if seconds <= 0 {
            return 0;
        }
        let mut java = match own_java() {
            Ok(j) => j,
            Err(e) => {
                say!(self, "{e}");
                return 0;
            }
        };
        let Some(first) = first else { return 0 };
        let tmp = std::env::temp_dir().join(format!("wittybluray-bdj-{}", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(&tmp) {
            warn!(self, "{e}");
            return 1;
        }
        let code = self.bdj_run(d, &mut java, &tmp, &jars, &first, seconds, out, keys);
        let _ = std::fs::remove_dir_all(&tmp);
        code
    }

    #[allow(clippy::too_many_arguments)]
    fn bdj_run(
        &mut self,
        d: &Arc<Disc>,
        java: &mut Java,
        tmp: &Path,
        jars: &BTreeSet<String>,
        first: &BDJObject,
        seconds: i64,
        out: &str,
        keys: &[String],
    ) -> u8 {
        let cache = tmp.join("c");
        if let Ok(mut refused) = java.refused(&cache, &Self::jdk_names(d, jars))
            && !refused.is_empty()
        {
            refused.sort();
            say!(self, "{} Java library classes they name are refused by the sandbox:", refused.len());
            for c in &refused {
                say!(self, "  {c}");
            }
        }
        say!(self, "running object {} with {} for {seconds} seconds", first.name, java.path.display());
        let mut o = bdj::Options::new(java.clone(), cache, tmp.join("w"), tmp.join("p"));
        o.log = Some(Box::new(|s: &str| println!("  java: {s}")));
        let (gone, left) = std::sync::mpsc::channel();
        o.on_exit = Some(Box::new(move |_, _| {
            let _ = gone.send(());
        }));
        o.on_event = Some(Box::new(|e: bdj::Event| {
            if e.kind != "gpr" && e.kind != "psr" {
                println!("  app: {} {}", e.kind, e.args.join(" "));
            }
        }));
        let h = match bdj::Host::start(d, o) {
            Ok(h) => h,
            Err(e) => {
                say!(self, "{e}");
                return 1;
            }
        };
        h.sync(&Registers::new(&RegisterOptions::default()));
        h.start_title(0xffff, first);
        // Keys go in evenly through the run, each after the menu has had time to show.
        let each = Duration::from_secs(seconds as u64) / (keys.len() as u32 + 1);
        for k in keys {
            std::thread::sleep(each);
            let Some(code) = key_code(k) else {
                say!(self, "no key called {k:?}");
                continue;
            };
            say!(self, "  pressing {k}");
            h.send(&format!("key {code}"));
        }
        std::thread::sleep(each);
        say!(self, "{} pictures drawn", h.version());
        if let Some(u) = h.usage() {
            say!(
                self,
                "the Java process holds {} MB and {} threads, and has used {}s of processor time",
                u.memory >> 20,
                u.threads,
                (u.cpu.as_secs_f64()).round() as u64
            );
        }
        if !out.is_empty() && h.version() > 0 {
            let (b, _) = h.png();
            match std::fs::write(out, b) {
                Ok(()) => say!(self, "the last picture is in {out}"),
                Err(e) => say!(self, "{e}"),
            }
        }
        h.close();
        // Its folder is removed next: not while Java or what clears up after it still uses it.
        let _ = left.recv_timeout(Duration::from_secs(10));
        0
    }
}

/// The remote's keys by name, for pressing during a run.
fn key_code(name: &str) -> Option<i32> {
    Some(match name {
        "up" => 38,
        "down" => 40,
        "left" => 37,
        "right" => 39,
        "enter" => 10,
        "red" => 403,
        "green" => 404,
        "yellow" => 405,
        "blue" => 406,
        "popup" => 461,
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => 48 + i32::from(d.as_bytes()[0] - b'0'),
        _ => return None,
    })
}

/// Words what a step asks of the player.
fn describe(st: &Step) -> String {
    match st.kind {
        StepKind::Play => {
            let n = st.playlist.as_ref().map_or(0, |p| p.number);
            let mut s = format!("play playlist {n:05} from item {}", st.item);
            if st.time > 0 {
                let _ = write!(s, " at {}", hms(f64::from(st.time) / 45000.0));
            }
            if st.menu {
                let _ = write!(s, " with menu (IG PID {:#x}", st.ig_pid);
                if !st.ig_clip.is_empty() {
                    let _ = write!(s, " in clip {}", st.ig_clip);
                }
                s.push(')');
            }
            if st.title == 0xffff {
                s.push_str(" [first play]");
            } else {
                let _ = write!(s, " [title {}]", st.title);
            }
            s
        }
        StepKind::Stay => "stay".to_string(),
        k => format!("{k}: {}", st.reason),
    }
}

/// libbluray's second opinion, from the helper program the person named (`wittybluray-libbluray`); the note says
/// why there is none otherwise.
fn second_opinion(d: &Disc, helper: Option<&str>) -> (witty_bluray::Ranking, String, Cap) {
    match helper.map_or_else(|| Err("not asked: name the helper program with --libbluray <helper>".into()), |h| ask_helper(d, h)) {
        Ok(info) => {
            let cap = Cap { available: true, version: info.version.clone(), ..Default::default() };
            let opt = witty_bluray::RankOptions { second_opinion: Some(info.second_opinion()), ..Default::default() };
            (d.analyze(&opt), String::new(), cap)
        }
        Err(why) => {
            (d.analyze(&witty_bluray::RankOptions::default()), format!("libbluray: {why}"), Cap { reason: why, ..Default::default() })
        }
    }
}

/// Runs the helper once, on a copy of the disc's navigation files.
fn ask_helper(d: &Disc, helper: &str) -> Result<libbluray::Info, String> {
    let dir = std::env::temp_dir().join(format!("wittybluray-{}", std::process::id()));
    let said = libbluray::export(d, &dir)
        .map_err(|e| e.to_string())
        .and_then(|_| std::process::Command::new(helper).arg(&dir).output().map_err(|e| format!("{helper} couldn't be started: {e}")));
    let _ = std::fs::remove_dir_all(&dir);
    let said = said?;
    match serde_json::from_slice(&said.stdout) {
        Ok(Said::Info(info)) => Ok(info),
        Ok(Said::Failed { why }) => Err(why),
        _ if !said.status.success() => Err(format!("{helper} stopped while it read the disc ({})", said.status)),
        _ => Err(format!("{helper} isn't WittyBluray's helper for libbluray")),
    }
}

#[cfg(test)]
mod tests;
