// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The disc check: what an administrator is told about a Blu-ray. It opens the disc, says whether the video is encrypted, lists
//! what the disc holds, how the main feature was chosen, where the playlists, clip information and stream files
//! disagree, what a BD-J disc's Java programs need, and can press every button of every menu to find the ones
//! that lead nowhere. It writes down counts and numbers, never disc content, so a report is safe to send with a
//! bug report. Nothing is decrypted and no Java is run.
//!
//! The check reports through a [`Job`]: the module's check gives it progress and a way to stop it. [`check`]
//! gives the report, and [`CheckOutcome::where_fn`] says what a place in a file is used for.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use witty_disc_fs::{DiscFs, Entry, Image};

use crate::bdj::{Java, missing_classes};
use crate::heuristics::{Flag, RankOptions, Ranking};
use crate::ig::Menu;
use crate::mobj::Command;
use crate::mpls::Playlist;
use crate::nav::{Nav, NavOptions, Step, StepKind};
use crate::open::{Disc, open_fs};
use crate::{IndexObject, ObjectKind};

/// The most screens a crawl visits: a disc's menus have a few dozen; a crawl past this is going round in circles.
pub const MAX_SCREENS: usize = 300;
/// The most cells a crawl runs through looking for something to press (four to a playlist).
pub const MAX_SETTLE_CELLS: usize = 400;
/// The most different dead ends a crawl lists: more than a report can usefully show.
pub const MAX_DEAD_ENDS: usize = 50;
/// How many crashes end a crawl: one is a finding, three mean the rest of the crawl can't be trusted.
pub const MAX_CRASHES: usize = 3;
/// How long a crawl may take.
pub const CRAWL_BUDGET: Duration = Duration::from_secs(600);
/// Past this many seconds a title is the film: a walk stops there.
pub const LONG_TITLE_SEC: f64 = 600.0;
/// A JAR bigger than this isn't read: a disc's application JARs are a few megabytes, and the check holds one at once.
pub const MAX_JAR_BYTES: i64 = 64 << 20;
/// The most JAR files looked into: as many as the ranking's static look reads (bdjstatic's `MAX_BDJ_JARS`).
pub const MAX_JARS: usize = 32;
/// An IG stream's first display set comes early in its clip; this is how far to look, in packets, before deciding
/// it isn't there.
pub const MENU_SCAN_PACKETS: u32 = 1 << 20;

/// What is said to someone whose disc is encrypted.
pub const ENCRYPTED_ADVICE: &str =
    "Encrypted discs aren't supported, and nothing here can change that. A disc without copy protection will play.";

/// How bad a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// All is well.
    Ok,
    /// Something to know.
    Info,
    /// Something that may matter.
    Warn,
    /// Something wrong.
    Problem,
}

/// One thing found.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Finding {
    /// How bad it is.
    pub severity: Severity,
    /// A short title.
    pub title: String,
    /// What it is.
    pub what: String,
    /// What to do about it.
    pub fix: String,
    /// The lines under it.
    pub details: Vec<String>,
    /// How many more lines there were than are shown.
    pub more: usize,
}

impl Finding {
    /// A finding with a title and a text.
    pub fn new(severity: Severity, title: impl Into<String>, what: impl Into<String>) -> Finding {
        Finding { severity, title: title.into(), what: what.into(), fix: String::new(), details: Vec::new(), more: 0 }
    }

    fn fix(mut self, fix: impl Into<String>) -> Finding {
        self.fix = fix.into();
        self
    }

    fn details(mut self, details: Vec<String>) -> Finding {
        self.details = details;
        self
    }

    fn more(mut self, more: usize) -> Finding {
        self.more = more;
        self
    }
}

/// What a check reports to: progress, findings, and whether to stop.
pub trait Job: Send + Sync {
    /// Says what the check is doing now and how far along it is (0 to 1).
    fn step(&self, phase: &str, fraction: f64);
    /// Says how far along the check is (0 to 1).
    fn progress(&self, fraction: f64);
    /// Adds a finding.
    fn add(&self, finding: Finding);
    /// Gives the disc's name when nothing else did.
    fn set_label(&self, label: &str);
    /// Rests as long as a read took when the host is busy; false when the check should stop.
    fn rest(&self, spent: Duration) -> bool;
    /// Whether the check was told to stop.
    fn stopped(&self) -> bool;
}

/// A [`Job`] that keeps what it is told: the findings, the label and the last progress.
#[derive(Default)]
pub struct Collector {
    inner: Mutex<CollectorState>,
    stop: std::sync::atomic::AtomicBool,
    #[allow(clippy::type_complexity)]
    on_progress: Option<Box<dyn Fn(f64, &str) + Send + Sync>>,
}

#[derive(Default)]
struct CollectorState {
    findings: Vec<Finding>,
    label: String,
    phase: String,
    fraction: f64,
}

impl Collector {
    /// A collector that calls `f` with the progress and the phase every time they change.
    pub fn with_progress(f: impl Fn(f64, &str) + Send + Sync + 'static) -> Collector {
        Collector { on_progress: Some(Box::new(f)), ..Default::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CollectorState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The findings so far.
    pub fn findings(&self) -> Vec<Finding> {
        self.lock().findings.clone()
    }

    /// The label the check gave the disc, if it did.
    pub fn label(&self) -> String {
        self.lock().label.clone()
    }

    /// The progress last reported.
    pub fn fraction(&self) -> f64 {
        self.lock().fraction
    }

    /// Tells the check to stop.
    pub fn stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Job for Collector {
    fn step(&self, phase: &str, fraction: f64) {
        {
            let mut s = self.lock();
            s.phase = phase.to_string();
            s.fraction = fraction;
        }
        if let Some(f) = &self.on_progress {
            f(fraction, phase);
        }
    }
    fn progress(&self, fraction: f64) {
        let phase = {
            let mut s = self.lock();
            s.fraction = fraction;
            s.phase.clone()
        };
        if let Some(f) = &self.on_progress {
            f(fraction, &phase);
        }
    }
    fn add(&self, finding: Finding) {
        self.lock().findings.push(finding);
    }
    fn set_label(&self, label: &str) {
        self.lock().label = label.to_string();
    }
    fn rest(&self, _spent: Duration) -> bool {
        !self.stopped()
    }
    fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// What the long parts of a check are, and where they go on the progress bar.
#[derive(Clone, Debug)]
pub struct DiscOptions {
    /// Press every menu button.
    pub crawl: bool,
    /// Where the crawl starts on the progress bar.
    pub from: f64,
    /// Where it ends.
    pub to: f64,
    /// How long the crawl may take.
    pub crawl_budget: Duration,
    /// A disc's Java programs are turned on, on this server.
    pub bdj: bool,
    /// The Java to use; empty finds it.
    pub java: String,
    /// What a libbluray installed on this machine read of the disc, to compare (the module asks its own
    /// `libbluray` process; nothing here loads the library). None unless given.
    #[cfg(feature = "libbluray")]
    pub libbluray: Option<crate::libbluray::Info>,
}

impl Default for DiscOptions {
    fn default() -> DiscOptions {
        DiscOptions {
            crawl: false,
            from: 0.0,
            to: 1.0,
            crawl_budget: CRAWL_BUDGET,
            bdj: false,
            java: String::new(),
            #[cfg(feature = "libbluray")]
            libbluray: None,
        }
    }
}

/// Says what a place in a file is used for: the file's name on the disc and a byte offset in.
pub type WhereFn = Box<dyn Fn(&str, i64) -> String + Send + Sync>;

/// What is known afterwards: whether a damage scan should expect scrambled video, and what a place in a file is
/// used for.
pub struct CheckOutcome {
    /// The disc's video is encrypted.
    pub scrambled: bool,
    /// Words for a place in a file; empty when the disc was not opened.
    pub where_fn: WhereFn,
}

/// Keeps the first `max` of a list and says how many were left out.
fn clip(mut list: Vec<String>, max: usize) -> (Vec<String>, usize) {
    let total = list.len();
    list.truncate(max);
    let more = total - list.len();
    (list, more)
}

/// Runs a part of the check so that a crash in the engine is a finding, not the end of the check.
fn engine(job: &dyn Job, phase: &str, f: impl FnOnce()) -> bool {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(()) => true,
        Err(p) => {
            job.add(
                Finding::new(
                    Severity::Problem,
                    "The engine crashed on this disc",
                    format!("The disc engine crashed while {phase}. That's a bug, and is itself a useful result."),
                )
                .fix("Please send this report (it holds no disc content) with a bug report.")
                .details(vec![format!("The engine said: {}", panic_text(&p))]),
            );
            false
        }
    }
}

fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "an unknown fault".to_string()
    }
}

/// Words a size.
pub fn bytes_text(n: i64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.0} MB", n as f64 / (1u64 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.0} KB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

/// Words a time as h:mm:ss.
pub fn hms(sec: f64) -> String {
    let s = (sec + 0.5) as i64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn format_name(f: &str) -> String {
    match f {
        "udf" => "UDF".into(),
        "iso9660" => "ISO 9660".into(),
        other => other.into(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// A duration in words, to the second: `10 minutes`, `1 minute 30 seconds`, `45 seconds`.
fn duration_words(d: Duration) -> String {
    let (m, s) = (d.as_secs() / 60, d.as_secs() % 60);
    let minutes = plural(usize::try_from(m).unwrap_or(usize::MAX), "minute", "minutes");
    let seconds = plural(usize::try_from(s).unwrap_or(0), "second", "seconds");
    match (m, s) {
        (0, _) => seconds,
        (_, 0) => minutes,
        _ => format!("{minutes} {seconds}"),
    }
}

fn kind_sentence(fs: &dyn DiscFs) -> String {
    if fs.is_image() { format!("A {} image", format_name(fs.format())) } else { "A folder".to_string() }
}

/// An open disc file system shared by the check and the engine, which wants to own one.
pub struct SharedFs(pub Arc<dyn DiscFs>);

impl DiscFs for SharedFs {
    fn label(&self) -> &str {
        self.0.label()
    }
    fn files(&self) -> &[Entry] {
        self.0.files()
    }
    fn open(&self, path: &str) -> std::io::Result<Arc<dyn Image>> {
        self.0.open(path)
    }
    fn is_image(&self) -> bool {
        self.0.is_image()
    }
    fn format(&self) -> &'static str {
        self.0.format()
    }
    fn place(&self, path: &str) -> std::io::Result<witty_disc_fs::Place> {
        self.0.place(path)
    }
    fn read_file_partial(&self, path: &str, max: i64) -> std::io::Result<(Vec<u8>, Option<std::io::Error>)> {
        self.0.read_file_partial(path, max)
    }
}

// ---------------------------------------------------------------------------
// The check
// ---------------------------------------------------------------------------

/// Checks a disc, reporting to `job`. The disc is only read.
pub fn check(job: &dyn Job, fs: Arc<dyn DiscFs>, o: &DiscOptions) -> CheckOutcome {
    let none = || -> WhereFn { Box::new(|_, _| String::new()) };
    job.step("Reading the Blu-ray's index files", 0.05);
    let mut opened = None;
    let mut err = None;
    if !engine(job, "opening the Blu-ray", || match open_fs(Box::new(SharedFs(fs.clone()))) {
        Ok(d) => opened = Some(d),
        Err(e) => err = Some(e),
    }) {
        return CheckOutcome { scrambled: false, where_fn: none() };
    }
    let Some(d) = opened else {
        let said = err.map(|e| e.cause()).unwrap_or_default();
        job.add(
            Finding::new(
                Severity::Problem,
                "The Blu-ray can't be opened",
                "The engine couldn't find anything to play: no usable index and no playlists.",
            )
            .fix("Make a new copy of the disc, with its whole BDMV folder.")
            .details(vec![format!("The engine said: {said}")]),
        );
        return CheckOutcome { scrambled: false, where_fn: none() };
    };
    let d = Arc::new(d);
    if fs.label().is_empty()
        && let Some(m) = d.meta()
    {
        job.set_label(&m.name);
    }
    let size: i64 = fs.files().iter().map(|f| f.size).sum();
    job.add(Finding::new(Severity::Ok, "This is a Blu-ray", format!("{}, {}.", kind_sentence(fs.as_ref()), bytes_text(size))));

    job.step("Checking whether the video is encrypted", 0.1);
    engine(job, "checking whether the video is encrypted", || encryption(job, &d));

    job.step("Reading the playlists and clips", 0.14);
    let mut main: Option<Arc<Playlist>> = None;
    engine(job, "reading the playlists and clips", || {
        main = d.main_playlist().cloned();
        damaged(job, &d);
        structure(job, &d, main.as_deref());
        ranking_report(job, &d);
        clips(job, &d, main.as_deref());
    });
    #[cfg(feature = "libbluray")]
    if let Some(info) = &o.libbluray {
        job.step("Comparing with libbluray", 0.16);
        engine(job, "comparing with libbluray", || libbluray_cross_check(job, &d, info));
    }

    if d.bdj {
        job.step("Looking at the disc's Java programs", 0.17);
        engine(job, "looking at the disc's Java programs", || bdj_report(job, &d, o));
    }
    if job.stopped() {
        let _ = d.close();
        return CheckOutcome { scrambled: d.encrypted, where_fn: none() };
    }

    if o.crawl {
        if d.encrypted {
            job.add(Finding::new(
                Severity::Info,
                "The menu buttons weren't pressed",
                "The disc's streams are encrypted, and its menus are in those streams, so they can't be read.",
            ));
        } else {
            job.step("Pressing every menu button", o.from);
            crawl(job, &d, o);
        }
    }
    let scrambled = d.encrypted;
    let where_fn = where_words(&d, main.as_deref());
    let _ = d.close();
    CheckOutcome { scrambled, where_fn }
}

fn encryption(job: &dyn Job, d: &Disc) {
    if d.encrypted {
        job.add(
            Finding::new(
                Severity::Problem,
                "This Blu-ray is encrypted",
                "Its streams are protected with AACS. The server never decrypts anything, so it won't play here.",
            )
            .fix(ENCRYPTED_ADVICE),
        );
    } else if d.aacs_folder {
        job.add(Finding::new(
            Severity::Ok,
            "The video isn't encrypted",
            "The disc still has an AACS folder, as decrypted copies usually do, but samples of the streams are clear.",
        ));
    } else {
        job.add(Finding::new(
            Severity::Ok,
            "The video isn't encrypted",
            "Samples of the streams are clear, and the disc has no AACS folder.",
        ));
    }
    if d.bd_plus {
        let mut advice = ENCRYPTED_ADVICE.chars();
        let lower: String = advice.next().map(|c| c.to_lowercase().collect::<String>()).unwrap_or_default() + advice.as_str();
        job.add(
            Finding::new(
                Severity::Warn,
                "This Blu-ray has a BD+ program",
                "The server doesn't run BD+. On a copy that wasn't fully converted, parts of the picture can be damaged on purpose, and only the disc's own program would repair them.",
            )
            .fix(format!("If the picture breaks up, {lower}")),
        );
    }
}

fn damaged(job: &dyn Job, d: &Disc) {
    if d.damaged.is_empty() {
        return;
    }
    let index_gone = d.damaged.iter().any(|n| {
        let up = n.to_uppercase();
        up.starts_with("INDEX") || up.starts_with("MOVIEOBJ")
    });
    let (list, more) = clip(d.damaged.clone(), 50);
    if index_gone {
        job.add(
            Finding::new(
                Severity::Problem,
                "The disc's program files are damaged",
                "Neither these files nor their backups could be read. Without its program the disc has no menus, though its playlists may still play.",
            )
            .fix("Make a new copy of the disc.")
            .details(list)
            .more(more),
        );
        return;
    }
    job.add(
        Finding::new(
            Severity::Warn,
            "Some playlists or clip files are damaged",
            "Neither these files nor their backups could be read, and the rest of the disc works without them. What they describe won't play.",
        )
        .fix("Make a new copy of the disc if what's missing matters to you.")
        .details(list)
        .more(more),
    );
}

fn chapters(pl: &Playlist) -> usize {
    pl.marks.iter().filter(|m| m.type_ == 1).count()
}

fn object_words(o: &IndexObject) -> &'static str {
    match o.kind {
        ObjectKind::Hdmv if o.interactive => "HDMV, with a menu",
        ObjectKind::Hdmv => "HDMV",
        ObjectKind::Bdj => "BD-J (Java)",
        ObjectKind::None => "nothing",
    }
}

fn video_format(n: i32) -> &'static str {
    match n {
        1 => "480i",
        2 => "576i",
        3 => "480p",
        4 => "1080i",
        5 => "720p",
        6 => "1080p",
        7 => "576p",
        8 => "2160p",
        _ => "",
    }
}

/// Writes down what the disc holds: only counts and numbers.
fn structure(job: &dyn Job, d: &Disc, main: Option<&Playlist>) {
    let mut det = vec![format!(
        "{}, {}, {}",
        plural(d.playlists.len(), "playlist", "playlists"),
        plural(d.clips.len(), "clip", "clips"),
        plural(d.movie_objects.len(), "movie object", "movie objects")
    )];
    let ix = &d.index;
    let (mut hdmv, mut java) = (0, 0);
    for t in &ix.titles {
        match t.object.kind {
            ObjectKind::Hdmv => hdmv += 1,
            ObjectKind::Bdj => java += 1,
            ObjectKind::None => {}
        }
    }
    det.push(format!("First play: {}", object_words(&ix.first_play)));
    det.push(format!("Top menu: {}", object_words(&ix.top_menu)));
    det.push(format!("Titles: {hdmv} HDMV, {java} BD-J"));
    if ix.version.as_str() >= "0300" {
        det.push("Ultra HD Blu-ray format".into());
    }
    if d.stereo3d {
        det.push("Has 3D (it plays here as 2D)".into());
    }
    if d.recording {
        det.push("A recording rather than a pressed disc: each clip plays by itself".into());
    }
    if let Some(main) = main
        && let Some(it) = main.items.first()
    {
        det.push(format!(
            "Main feature (best guess): playlist {:05}, {}, {}, {}",
            main.number,
            hms(d.playlist_duration(main)),
            plural(chapters(main), "chapter", "chapters"),
            plural(main.items.len(), "clip", "clips")
        ));
        let mut line = format!(
            "{}, {}",
            plural(it.audio.len(), "audio track", "audio tracks"),
            plural(it.pg.len(), "subtitle track", "subtitle tracks")
        );
        if it.angles.len() > 1 {
            line += &format!(", {}", plural(it.angles.len(), "angle", "angles"));
        }
        det.push(line);
        for v in it.video.iter() {
            let mut s = format!("Video: {}", v.coding_name());
            let f = video_format(v.format);
            if !f.is_empty() {
                s += &format!(" {f}");
            }
            match v.dynamic_range {
                1 => s += ", HDR10",
                2 => s += ", Dolby Vision",
                _ => {}
            }
            if v.hdr10_plus {
                s += ", HDR10+";
            }
            det.push(s);
        }
        if !it.dv.is_empty() {
            det.push("Has a Dolby Vision layer".into());
        }
    }
    // The longest few: enough to see what the disc is like. A disc with hundreds of playlists usually has decoys.
    let mut nums: Vec<(i32, f64)> = d.playlists.iter().map(|(n, p)| (*n, d.playlist_duration(p))).collect();
    nums.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    let shown = nums.len().min(12);
    for (n, dur) in nums.iter().take(shown) {
        let pl = &d.playlists[n];
        det.push(format!(
            "Playlist {n:05}: {}, {}, {}",
            hms(*dur),
            plural(pl.items.len(), "clip", "clips"),
            plural(chapters(pl), "chapter", "chapters")
        ));
    }
    let mut what = "What the disc's index says it holds. The longest playlists are listed.".to_string();
    if d.playlists.len() > 100 {
        what += " A disc with this many playlists often has decoys, added as copy protection: the main feature guess skips them.";
    }
    job.add(Finding::new(Severity::Info, "What's on this Blu-ray", what).details(det).more(nums.len() - shown));
    if main.is_none() {
        job.add(Finding::new(
            Severity::Warn,
            "No main feature can be told apart",
            "No playlist on this disc reads as a whole film: each one names a clip that's missing, or runs past a clip's end.",
        ));
    }
}

/// Lists the ranked playlists with their reasons, and warns about decoys. Only the disc's unencrypted structure is
/// read.
fn ranking_report(job: &dyn Job, d: &Disc) {
    let r = d.analyze(&RankOptions::default());
    if r.candidates.is_empty() {
        return;
    }
    let mut det = Vec::new();
    let shown = r.candidates.len().min(8);
    for c in r.candidates.iter().take(shown) {
        let mut line = format!("Playlist {:05}: {}, score {:.1}, {}", c.playlist_num, hms(c.duration), c.score, c.class);
        let fl = c.flags.to_string();
        if !fl.is_empty() {
            line += &format!(" ({})", fl.replace(',', ", "));
        }
        det.push(line);
        for why in &c.reasons {
            det.push(format!("    {why}"));
        }
    }
    let mut what = "How the engine chose the main feature: every playlist is scored from the disc's navigation and clip information alone."
        .to_string();
    if r.bdj {
        what += " The disc starts with a Java program, which isn't run for this: its class files are read for the playlists they name, and the playlists' structure decides the rest.";
    }
    if let Some(main) = r.main {
        what += &format!(" Confidence in playlist {main:05}: {} ({:.2}).", r.confidence_label, r.confidence);
        for w in &r.why {
            det.push(format!("Why: {w}"));
        }
    }
    for e in &r.editions {
        det.push(format!("Edition: playlist {:05}, {} ({})", e.playlist, hms(e.duration), e.label));
    }
    if !r.episodes.is_empty() {
        let eps: Vec<String> = r.episodes.iter().map(|e| format!("{:05}", e.playlist)).collect();
        det.push(format!("Episodes in order: {}", eps.join(", ")));
    }
    job.add(Finding::new(Severity::Info, "Ranked playlists", what).details(det).more(r.candidates.len() - shown));
    if r.main.is_some() && r.confidence_label == "low" {
        job.add(
            Finding::new(
                Severity::Warn,
                "The main feature is a guess",
                "Nothing on this disc that can be read without playing it says for sure which playlist is the film.",
            )
            .fix("If the wrong film plays, start it from the disc's own menu, or pick another playlist from the disc's page.")
            .details(r.why.clone()),
        );
    }
    consistency_report(job, d);
    decoys_report(job, &r);
    for w in &r.warnings {
        if w.starts_with("Close call") {
            job.add(Finding::new(Severity::Info, "The main feature was a close call", w.clone()));
        }
    }
}

fn decoys_report(job: &dyn Job, r: &Ranking) {
    if r.decoys.is_empty() {
        return;
    }
    let mut list = Vec::new();
    for n in &r.decoys {
        let mut why = String::new();
        if let Some(c) = r.candidate(*n) {
            let fl = Flag(c.flags.0 & !(Flag::DECOY.0 | Flag::MAIN.0));
            if fl.0 != 0 {
                why = format!(": {}", fl.to_string().replace(',', ", "));
            }
        }
        list.push(format!("Playlist {n:05}{why}"));
    }
    let (list, more) = clip(list, 50);
    let warn: Vec<&str> = r.warnings.iter().filter(|w| w.contains("decoy")).map(String::as_str).collect();
    job.add(
        Finding::new(Severity::Warn, "This Blu-ray has decoy playlists", warn.join(" "))
            .fix("Nothing to do: the decoys are skipped when the disc plays. If the wrong film plays, pick another playlist from the disc's page.")
            .details(list)
            .more(more),
    );
}

/// Lists where the playlists, the clip information and the stream files disagree.
fn consistency_report(job: &dyn Job, d: &Disc) {
    let (mut errs, mut warns) = (Vec::new(), Vec::new());
    for x in d.consistency() {
        match x.severity.as_str() {
            "error" => errs.push(x.what.clone()),
            "warn" => warns.push(x.what.clone()),
            _ => {}
        }
    }
    let mut notes: Vec<String> = d.from_backup.iter().map(|n| format!("{n} was read from the disc's BACKUP folder")).collect();
    notes.extend(d.notes.iter().cloned());
    if !notes.is_empty() {
        let (list, more) = clip(notes, 30);
        job.add(
            Finding::new(
                Severity::Info,
                "How this copy was read",
                "Remarks on reading the disc's structure that aren't damage by themselves.",
            )
            .details(list)
            .more(more),
        );
    }
    if errs.len() + warns.len() == 0 {
        return;
    }
    let total = errs.len() + warns.len();
    errs.extend(warns);
    let (list, more) = clip(errs, 40);
    debug_assert_eq!(list.len() + more, total);
    let mut sev = Severity::Info;
    if let Some(main) = d.main_playlist()
        && d.consistency().iter().any(|x| x.playlist == main.number && x.severity != "info")
    {
        sev = Severity::Warn;
    }
    job.add(
        Finding::new(
            sev,
            "The disc's structures disagree with each other",
            "Playlists, clip information and stream files describe the same video, and on this copy they don't agree everywhere. On a disc with decoy playlists most of these are the decoys; when they name the main feature, the copy is incomplete.",
        )
        .details(list)
        .more(more),
    );
}

/// Compares each clip's stream file with what its information says.
fn clips(job: &dyn Job, d: &Disc, main: Option<&Playlist>) {
    let in_main: HashSet<&str> = main.map(|m| m.items.iter().map(|i| i.clip.as_str()).collect()).unwrap_or_default();
    let (mut missing, mut short) = (Vec::new(), Vec::new());
    let mut missing_main = 0;
    for (n, c) in &d.clips {
        let ext = match d.clip_extents(n) {
            Ok(e) if !e.is_empty() => e,
            _ => {
                missing.push(n.clone());
                if in_main.contains(n.as_str()) {
                    missing_main += 1;
                }
                continue;
            }
        };
        let size: i64 = ext.iter().map(|e| e.length).sum();
        let want = c.size();
        if want > 0 && size < want {
            short.push(format!("{n}: {} of {}", bytes_text(size), bytes_text(want)));
            if in_main.contains(n.as_str()) {
                missing_main += 1;
            }
        }
    }
    let sev = if missing_main > 0 { Severity::Problem } else { Severity::Warn };
    if !missing.is_empty() {
        let (list, more) = clip(missing, 50);
        job.add(
            Finding::new(
                sev,
                "Video files of this Blu-ray are missing",
                "The disc describes these clips, but their stream files aren't there.",
            )
            .fix("Make a new copy of the disc, with its whole BDMV folder.")
            .details(list)
            .more(more),
        );
    }
    if !short.is_empty() {
        let (list, more) = clip(short, 50);
        job.add(
            Finding::new(
                sev,
                "Some video files are shorter than they should be",
                "These stream files hold less than the disc's own information says. The copy may have stopped early.",
            )
            .fix("Make a new copy of the disc.")
            .details(list)
            .more(more),
        );
    }
}

/// Accepts the plain names discs use: a name from a table on the disc must not lead out of its folder.
fn safe_jar_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Reports a disc's Java programs from their files alone. The disc's code is never run here: only the names its
/// classes refer to are read.
fn bdj_report(job: &dyn Job, d: &Disc, o: &DiscOptions) {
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
    let mut jars: BTreeSet<String> = BTreeSet::new();
    let mut apps = 0;
    let mut bad = Vec::new();
    for n in &names {
        let Ok(obj) = d.bdj_object(n) else {
            bad.push(n.clone());
            continue;
        };
        apps += obj.apps.len();
        for a in &obj.apps {
            if safe_jar_name(&a.base_dir) {
                jars.insert(a.base_dir.clone());
            }
        }
        for c in &obj.cache {
            if !c.dir && safe_jar_name(&c.name) {
                jars.insert(c.name.clone());
            }
        }
    }
    let mut classes = 0;
    let mut missing: BTreeMap<String, usize> = BTreeMap::new();
    let mut unread = Vec::new();
    let mut skipped = 0;
    for (i, jar) in jars.iter().enumerate() {
        if job.stopped() {
            return;
        }
        if i >= MAX_JARS {
            skipped = jars.len() - i;
            break;
        }
        let start = Instant::now();
        let b = match d.read_program_file(&format!("JAR/{jar}.jar"), MAX_JAR_BYTES + 1) {
            Err(_) => {
                unread.push(format!("{jar}.jar: can't be read"));
                continue;
            }
            Ok(b) if b.len() as i64 > MAX_JAR_BYTES => {
                unread.push(format!("{jar}.jar: over the {} this check reads", bytes_text(MAX_JAR_BYTES)));
                continue;
            }
            Ok(b) => b,
        };
        match missing_classes(&b) {
            Err(e) => {
                unread.push(format!("{jar}.jar: {}", e.cause()));
                continue;
            }
            Ok((m, n)) => {
                classes += n;
                for (k, v) in m {
                    *missing.entry(k).or_default() += v.len();
                }
            }
        }
        if !job.rest(start.elapsed()) {
            return;
        }
    }
    let det = vec![format!(
        "{}, {}, {}, {}",
        plural(names.len(), "BD-J object", "BD-J objects"),
        plural(apps, "application", "applications"),
        plural(jars.len(), "JAR file", "JAR files"),
        plural(classes, "class", "classes")
    )];
    job.add(
        Finding::new(
            Severity::Info,
            "This Blu-ray uses Java (BD-J) menus",
            "Part of what this disc shows comes from Java programs on it. This check only reads what's in them: it never runs the disc's code.",
        )
        .details(det),
    );
    let java = Java::find(&o.java);
    if !o.bdj {
        let mut what = "It's off here, so the disc plays from its playlists, without its Java menus.".to_string();
        if java.is_err() {
            what += " The Java it needs is missing from this copy too.";
        }
        job.add(
            Finding::new(Severity::Info, "BD-J is turned off", what)
                .fix("To try the disc's own menus, turn BD-J on under Settings, Playback & discs. It's off by default because it runs the disc's code."),
        );
    } else if java.is_err() {
        job.add(
            Finding::new(
                Severity::Warn,
                "BD-J is on, but there is no Java",
                "Without Java the disc plays from its playlists, without its Java menus.",
            )
            .fix("Java comes with the program. If you named a Java of your own under Settings, Playback & discs, correct or empty that setting; otherwise install the program again."),
        );
    } else {
        job.add(Finding::new(
            Severity::Ok,
            "BD-J is on and Java was found",
            "This disc's menus can be tried. Retail discs are largely untested, so yours may not work yet.",
        ));
    }
    if !bad.is_empty() {
        let (list, more) = clip(bad, 50);
        job.add(
            Finding::new(
                Severity::Warn,
                "Some BD-J objects are damaged",
                "Neither these objects nor their backups can be read. The titles they belong to can't start their Java programs.",
            )
            .details(list)
            .more(more),
        );
    }
    if !unread.is_empty() || skipped > 0 {
        let (list, more) = clip(unread, 50);
        let what = if skipped > 0 {
            format!("These weren't looked into, and neither were the last {skipped}: a disc rarely has so many.")
        } else {
            "These weren't looked into.".to_string()
        };
        job.add(Finding::new(Severity::Warn, "Some JAR files weren't read", what).details(list).more(more));
    }
    if !missing.is_empty() {
        let lines: Vec<String> =
            missing.iter().take(50).map(|(k, v)| format!("{k} (named by {})", plural(*v, "class", "classes"))).collect();
        let more = missing.len() - lines.len();
        job.add(
            Finding::new(
                Severity::Info,
                "This disc's code names platform parts the server's runtime lacks",
                "A disc fails only if it actually reaches that code, so this doesn't have to mean trouble. It's what a report about a BD-J disc needs.",
            )
            .details(lines)
            .more(more),
        );
    } else if classes > 0 {
        job.add(Finding::new(Severity::Ok, "The server's runtime has every platform part this disc's code names", ""));
    }
}

/// Says where what a libbluray installed on this machine read of the disc differs from WittyBluray.
#[cfg(feature = "libbluray")]
fn libbluray_cross_check(job: &dyn Job, d: &Disc, info: &crate::libbluray::Info) {
    if let Err(e) = crate::libbluray::allowed(d) {
        job.add(Finding::new(Severity::Info, "libbluray didn't compare this disc", e.to_string()));
        return;
    }
    let got = crate::libbluray::compare(d, info);
    let version = &info.version;
    if got.is_empty() {
        job.add(Finding::new(
            Severity::Ok,
            "libbluray reads the playlists the same way",
            format!(
                "libbluray {version}, which comes with this program, was asked too. Its list of playlists, their lengths, chapters and angles, and the feature it would pick all match WittyBluray's."
            ),
        ));
        return;
    }
    let list: Vec<String> = got.iter().map(ToString::to_string).collect();
    let (list, more) = clip(list, 50);
    job.add(
        Finding::new(
            Severity::Info,
            "libbluray reads some of this disc differently",
            format!(
                "libbluray {version}, which comes with this program, was asked too, and these are where its reading of the disc's navigation differs from WittyBluray's. WittyBluray's answer is the one used. libbluray picks the feature by length and drops playlists it finds unusable, so differences are expected on discs with decoys."
            ),
        )
        .details(list)
        .more(more),
    );
}

// ---------------------------------------------------------------------------
// The crawl
// ---------------------------------------------------------------------------

/// The different dead ends a crawl finds. One broken button can be reached along many paths, and the first path says
/// all there is to say.
#[derive(Default)]
pub(crate) struct DeadEnds {
    index: HashMap<String, usize>,
    pub(crate) lines: Vec<String>,
    counts: Vec<usize>,
    pub(crate) total: usize,
}

impl DeadEnds {
    pub(crate) fn add(&mut self, key: &str, line: String) {
        if let Some(i) = self.index.get(key) {
            self.counts[*i] += 1;
            return;
        }
        self.total += 1;
        if self.lines.len() >= MAX_DEAD_ENDS {
            return;
        }
        self.index.insert(key.to_string(), self.lines.len());
        self.lines.push(line);
        self.counts.push(0);
    }

    pub(crate) fn report(&self) -> Vec<String> {
        self.lines
            .iter()
            .zip(&self.counts)
            .map(|(line, n)| {
                if *n > 0 {
                    format!("{line} ({} to the same end)", plural(*n, "other path leads", "other paths lead"))
                } else {
                    line.clone()
                }
            })
            .collect()
    }
}

fn path_words(p: &[i64]) -> String {
    if p.is_empty() {
        return "Starting the disc".to_string();
    }
    let parts: Vec<String> = p.iter().map(ToString::to_string).collect();
    format!("Buttons {}", parts.join(" > "))
}

/// Words what a crawl found.
#[allow(clippy::too_many_arguments)]
fn report_crawl(
    job: &dyn Job,
    ok: bool,
    crashes: usize,
    screens: usize,
    pressed: usize,
    unvisited: usize,
    first: &str,
    dead: &DeadEnds,
    out_of_time: bool,
    budget: Duration,
) {
    if crashes > 0 {
        job.add(
            Finding::new(
                Severity::Problem,
                "The engine crashed on this disc",
                "The server's disc engine crashed while pressing a menu button. That's a bug in the server, and is itself a useful result: the same button would probably crash the player's session.",
            )
            .fix("Please send this report (it holds no disc content) with a bug report."),
        );
    }
    let summary =
        vec![format!("{} visited, {} pressed", plural(screens, "menu screen", "menu screens"), plural(pressed, "button", "buttons"))];
    if !ok {
        return;
    }
    let total = dead.total;
    if screens == 0 && total == 0 {
        job.add(Finding::new(Severity::Ok, "This disc has no menu to press", format!("On starting, {first}.")).details(summary));
        return;
    }
    let all = unvisited == 0 && !out_of_time;
    if !all {
        let why = if out_of_time {
            format!("the time limit of {}", duration_words(budget))
        } else {
            format!("the limit of {MAX_SCREENS} screens")
        };
        job.add(
            Finding::new(
                Severity::Info,
                "Not every menu was visited",
                format!(
                    "The check stopped at {why}, with {} still to see. Discs with games or many setup menus can go on for a long way.",
                    plural(unvisited, "screen", "screens")
                ),
            )
            .details(summary.clone()),
        );
    }
    if total == 0 {
        let title = if all { "Every menu button leads somewhere" } else { "Every menu button tried leads somewhere" };
        job.add(Finding::new(Severity::Ok, title, "Every button pressed led to another menu or to something playing.").details(summary));
        return;
    }
    let mut det = summary;
    det.extend(dead.report());
    job.add(
        Finding::new(
            Severity::Warn,
            plural(total, "menu button leads nowhere", "menu buttons lead nowhere"),
            "These paths end with nothing to do. A disc can do this on purpose (a button that ends the disc), but it's also how a problem in the engine or the copy shows up.",
        )
        .fix("If one of these is a button you need, send this report (it holds no disc content) with a bug report. Blu-ray buttons are numbered by the disc.")
        .details(det)
        .more(total - dead.lines.len()),
    );
}

/// What a crawl keeps of a Blu-ray menu: buttons and their commands, no pictures.
struct IgButton {
    id: i64,
    cmds: Vec<Command>,
}

struct IgGroup {
    default_valid: i64,
    buttons: Vec<IgButton>,
}

struct IgPage {
    id: i64,
    groups: Vec<IgGroup>,
}

impl IgPage {
    /// Follows what `Page::visible` does in the engine.
    fn visible(&self, enabled: &BTreeSet<i64>, disabled: &BTreeSet<i64>) -> Vec<&IgButton> {
        let mut out = Vec::new();
        for g in &self.groups {
            let mut pick = None;
            for (i, b) in g.buttons.iter().enumerate() {
                if enabled.contains(&b.id) && !disabled.contains(&b.id) {
                    pick = Some(i);
                    break;
                }
            }
            if pick.is_none() {
                for (i, b) in g.buttons.iter().enumerate() {
                    if b.id == g.default_valid && !disabled.contains(&b.id) {
                        pick = Some(i);
                    }
                }
            }
            if let Some(i) = pick {
                out.push(&g.buttons[i]);
            }
        }
        out
    }
}

struct IgMenu {
    pages: Vec<IgPage>,
}

impl IgMenu {
    fn page(&self, id: i64) -> Option<&IgPage> {
        self.pages.iter().find(|p| p.id == id)
    }

    fn first_page(&self) -> i64 {
        self.pages.first().map_or(0, |p| p.id)
    }

    /// Keeps only what a crawl needs of a loaded menu: pictures of a whole menu can run to many megabytes.
    fn of(m: &Menu) -> IgMenu {
        IgMenu {
            pages: m
                .pages
                .iter()
                .map(|p| IgPage {
                    id: p.id,
                    groups: p
                        .bogs
                        .iter()
                        .map(|g| IgGroup {
                            default_valid: g.default_valid,
                            buttons: g.buttons.iter().map(|b| IgButton { id: b.id, cmds: b.commands.clone() }).collect(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

type MenuKey = (String, u16);
type MenuEntry = Result<Arc<IgMenu>, String>;

struct Crawler<'a> {
    job: &'a dyn Job,
    d: &'a Arc<Disc>,
    deadline: Instant,
    menus: HashMap<MenuKey, MenuEntry>,
    pressed: usize,
    crashes: usize,
    dead: DeadEnds,
    bdj_seen: usize,
}

/// Where a crawl stands on a screen: the navigator, the step, the menu on show and which buttons were turned on or off.
struct Screen {
    nav: Nav,
    step: Step,
    menu: Arc<IgMenu>,
    page: i64,
    enabled: BTreeSet<i64>,
    disabled: BTreeSet<i64>,
    path: Vec<i64>,
}

/// What came of running on from a step.
#[derive(Default)]
struct Settled {
    step: Option<Step>,
    menu: Option<Arc<IgMenu>>,
    bad: String,
    fine: String,
}

impl Crawler<'_> {
    fn out_of_time(&self) -> bool {
        self.job.stopped() || Instant::now() >= self.deadline
    }

    /// Loads a step's menu once, keeping only its buttons.
    fn menu(&mut self, st: &Step) -> Result<Option<Arc<IgMenu>>, String> {
        let Some(pl) = &st.playlist else { return Ok(None) };
        if !st.menu || st.item >= pl.items.len() {
            return Ok(None);
        }
        let clip_name = if st.ig_clip.is_empty() { pl.items[st.item].clip.clone() } else { st.ig_clip.clone() };
        let key = (clip_name.clone(), st.ig_pid);
        if let Some(e) = self.menus.get(&key) {
            return e.clone().map(Some);
        }
        let start = Instant::now();
        let loaded = self.d.load_menu(&clip_name, st.ig_pid, MENU_SCAN_PACKETS);
        self.job.rest(start.elapsed());
        let entry: MenuEntry = match loaded {
            Ok(m) => Ok(Arc::new(IgMenu::of(&m))),
            Err(e) => Err(e.cause()),
        };
        self.menus.insert(key, entry.clone());
        entry.map(Some)
    }

    /// Runs on through whatever plays by itself until the viewer has a menu, the disc stops or hands over to Java, or
    /// something long starts.
    fn settle(&mut self, nav: &mut Nav, mut st: Step) -> Settled {
        for _ in 0..MAX_SETTLE_CELLS / 4 {
            if self.out_of_time() {
                return Settled { fine: "the check stopped".into(), ..Settled::default() };
            }
            match st.kind {
                StepKind::Stop => {
                    let mut why = "the disc stopped".to_string();
                    if !st.reason.is_empty() {
                        why += &format!(": {}", st.reason);
                    }
                    return Settled { step: Some(st), bad: why, ..Settled::default() };
                }
                StepKind::Unsupported => {
                    self.bdj_seen += 1;
                    return Settled { step: Some(st), fine: "it hands over to a Java program".into(), ..Settled::default() };
                }
                StepKind::Stay => return Settled { step: Some(st), fine: "the menu stays as it is".into(), ..Settled::default() },
                StepKind::Play => {}
            }
            let Some(pl) = st.playlist.clone() else {
                return Settled { step: Some(st), bad: "the engine gave no playlist to play".into(), ..Settled::default() };
            };
            let long = self.d.playlist_duration(&pl) > LONG_TITLE_SEC;
            let m = self.menu(&st);
            if let Err(e) = &m
                && !long
            {
                return Settled { bad: format!("its menu can't be read: {e}"), step: Some(st), ..Settled::default() };
            }
            // A film's pop-up menu is a menu like any other: its buttons get pressed too.
            if let Ok(Some(m)) = m
                && !m.pages.is_empty()
            {
                return Settled { step: Some(st), menu: Some(m), ..Settled::default() };
            }
            if long {
                let fine = format!("it plays playlist {:05} ({})", pl.number, hms(self.d.playlist_duration(&pl)));
                return Settled { step: Some(st), fine, ..Settled::default() };
            }
            if st.still_sec < 0.0 {
                return Settled {
                    step: Some(st),
                    bad: "it holds on a picture for ever, with no buttons to press".into(),
                    ..Settled::default()
                };
            }
            st = nav.playlist_ended();
        }
        Settled {
            step: Some(st),
            bad: format!("it gave up after {} playlists without reaching anything to press", MAX_SETTLE_CELLS / 4),
            ..Settled::default()
        }
    }

    /// Presses one button on a copy of the navigator.
    fn press(&mut self, cur: &Screen, b: &IgButton) -> (Settled, Option<Nav>) {
        let mut next = cur.nav.clone();
        self.pressed += 1;
        let page = u32::try_from(cur.page).unwrap_or(0);
        let id = u32::try_from(b.id).unwrap_or(0);
        let stepped = catch_unwind(AssertUnwindSafe(|| {
            next.set_menu_state(page, id);
            next.press_button(&b.cmds)
        }));
        let st = match stepped {
            Ok(st) => st,
            Err(p) => {
                self.crashes += 1;
                return (Settled { bad: format!("the engine crashed: {}", panic_text(&p)), ..Settled::default() }, None);
            }
        };
        if st.kind == StepKind::Stay {
            // Handled by the caller: a page or a button changed.
            return (Settled { step: Some(st), ..Settled::default() }, Some(next));
        }
        let settled = catch_unwind(AssertUnwindSafe(|| self.settle(&mut next, st)));
        match settled {
            Ok(s) => (s, Some(next)),
            Err(p) => {
                self.crashes += 1;
                (Settled { bad: format!("the engine crashed: {}", panic_text(&p)), ..Settled::default() }, None)
            }
        }
    }
}

/// Tells apart screens that differ only in which buttons are on.
fn button_state_key(enabled: &BTreeSet<i64>, disabled: &BTreeSet<i64>) -> String {
    if enabled.is_empty() && disabled.is_empty() {
        return String::new();
    }
    let list = |s: &BTreeSet<i64>| s.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
    format!("+[{}]-[{}]", list(enabled), list(disabled))
}

fn screen_key(st: &Step, page: i64) -> String {
    match &st.playlist {
        None => page.to_string(),
        Some(p) => format!("{}/{page}", p.number),
    }
}

/// Presses every button of every page of every menu it can reach, breadth first. Discs whose menus are Java
/// programs have nothing to press here.
fn crawl(job: &dyn Job, d: &Arc<Disc>, o: &DiscOptions) {
    let (from, to) = (o.from, o.to);
    let mut c = Crawler {
        job,
        d,
        deadline: Instant::now() + o.crawl_budget,
        menus: HashMap::new(),
        pressed: 0,
        crashes: 0,
        dead: DeadEnds::default(),
        bdj_seen: 0,
    };
    let (mut screens, mut unvisited) = (0usize, 0usize);
    let mut first = String::new();
    let ok = engine(job, "pressing Blu-ray menu buttons", || {
        let mut nav = Nav::new(d.clone(), NavOptions::default());
        let st = nav.start();
        let start = c.settle(&mut nav, st);
        let (Some(menu), Some(step)) = (start.menu.clone(), start.step.clone()) else {
            first = if start.bad.is_empty() { start.fine.clone() } else { start.bad.clone() };
            if !start.bad.is_empty() {
                c.dead.add(&start.bad, format!("{}: {}", path_words(&[]), start.bad));
            }
            return;
        };
        let sp = menu.first_page();
        let mut seen: HashSet<String> = HashSet::from([screen_key(&step, sp)]);
        // Only MAX_SCREENS screens are ever looked at, so no more are kept waiting: a menu of hundreds of buttons,
        // each to a menu of its own, would otherwise hold a copy of the player for every one. The rest are counted.
        let mut over = 0usize;
        let mut queue: VecDeque<Screen> =
            VecDeque::from([Screen { nav, step, menu, page: sp, enabled: BTreeSet::new(), disabled: BTreeSet::new(), path: Vec::new() }]);
        while let Some(cur) = queue.pop_front() {
            if screens >= MAX_SCREENS || c.out_of_time() || c.crashes >= MAX_CRASHES {
                queue.push_front(cur);
                break;
            }
            screens += 1;
            job.progress(from + (to - from) * screens as f64 / (screens + queue.len() + 1) as f64);
            let Some(page) = cur.menu.page(cur.page) else {
                let why = format!("it asks for page {}, which the menu doesn't have", cur.page);
                c.dead.add(&why, format!("{}: {why}", path_words(&cur.path)));
                continue;
            };
            for b in page.visible(&cur.enabled, &cur.disabled) {
                if b.cmds.is_empty() {
                    continue;
                }
                if c.out_of_time() || c.crashes >= MAX_CRASHES {
                    break;
                }
                let mut path = cur.path.clone();
                path.push(b.id);
                let (st, nx) = c.press(&cur, b);
                if c.out_of_time() {
                    continue;
                }
                if !st.bad.is_empty() {
                    c.dead.add(&st.bad, format!("{}: {}", path_words(&path), st.bad));
                } else if let Some(step) = &st.step
                    && step.kind == StepKind::Stay
                {
                    // The same menu, maybe on another page or with other buttons.
                    let Some(nx) = nx else { continue };
                    let mut next = Screen {
                        nav: nx,
                        step: cur.step.clone(),
                        menu: cur.menu.clone(),
                        page: cur.page,
                        enabled: cur.enabled.clone(),
                        disabled: cur.disabled.clone(),
                        path,
                    };
                    let mut changed = false;
                    if let Some(fx) = &step.effects {
                        if let Some(bp) = &fx.button_page
                            && bp.set_page
                        {
                            next.page = i64::from(bp.page);
                            changed = true;
                        }
                        for id in &fx.enable_button {
                            next.enabled.insert(i64::from(*id));
                            next.disabled.remove(&i64::from(*id));
                            changed = true;
                        }
                        for id in &fx.disable_button {
                            next.disabled.insert(i64::from(*id));
                            next.enabled.remove(&i64::from(*id));
                            changed = true;
                        }
                    }
                    let k = screen_key(&cur.step, next.page) + &button_state_key(&next.enabled, &next.disabled);
                    if changed && seen.insert(k) {
                        if screens + queue.len() < MAX_SCREENS {
                            queue.push_back(next);
                        } else {
                            over += 1;
                        }
                    }
                } else if let (Some(menu), Some(step), Some(nx)) = (st.menu, st.step, nx) {
                    let pg = menu.first_page();
                    let fresh = seen.insert(screen_key(&step, pg));
                    if fresh && screens + queue.len() >= MAX_SCREENS {
                        over += 1;
                    } else if fresh {
                        queue.push_back(Screen {
                            nav: nx,
                            step,
                            menu,
                            page: pg,
                            enabled: BTreeSet::new(),
                            disabled: BTreeSet::new(),
                            path,
                        });
                    }
                }
            }
        }
        unvisited = queue.len() + over;
    });
    if job.stopped() {
        return;
    }
    report_crawl(job, ok, c.crashes, screens, c.pressed, unvisited, &first, &c.dead, Instant::now() >= c.deadline, o.crawl_budget);
    if c.bdj_seen > 0 && screens > 0 {
        job.add(Finding::new(
            Severity::Info,
            "Some menu buttons hand over to Java programs",
            format!(
                "{}. What those programs do can't be seen without running them, and this check doesn't.",
                plural(c.bdj_seen, "button does", "buttons do")
            ),
        ));
    }
}

// ---------------------------------------------------------------------------
// Where a place in a file is used
// ---------------------------------------------------------------------------

/// Words which playlists a place in a stream file belongs to.
fn where_words(d: &Disc, main: Option<&Playlist>) -> WhereFn {
    let main_clips: HashSet<String> = main.map(|m| m.items.iter().map(|i| i.clip.clone()).collect()).unwrap_or_default();
    let mut users: HashMap<String, usize> = HashMap::new();
    for pl in d.playlists.values() {
        let mut here: HashSet<&str> = HashSet::new();
        for it in &pl.items {
            here.insert(it.clip.as_str());
        }
        for c in here {
            *users.entry(c.to_string()).or_default() += 1;
        }
    }
    Box::new(move |name: &str, _off: i64| {
        let base = name.rsplit('/').next().unwrap_or(name);
        let Some((stem, ext)) = base.rsplit_once('.') else { return String::new() };
        if !["m2ts", "mts", "m2t"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            return String::new();
        }
        if main_clips.contains(stem) {
            return "the main feature".to_string();
        }
        match users.get(stem) {
            None => "not used by any playlist".to_string(),
            Some(n) => format!("in {}", plural(*n, "playlist", "playlists")),
        }
    })
}
