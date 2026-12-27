// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where the module meets the disc engine (`witty-bluray`): the disc's item read through the host, the engine's
//! ranking turned into what the page and sources show (`model::Rank`),
//! the opener, the transcode of a playlist and the picture of a chapter. The routes call the engine through the
//! [`Engine`] trait, so they are tested with a stand-in as well as with the real thing.
//!
//! A ranking is kept in the module's store (`rank/<item>`) with the engine and the disc it was worked out for,
//! and in memory for the few discs being looked at (with the page's playlists, which are too many to store).

use crate::{
    disckey::{self, Cache},
    host::CxServer,
    model::*,
    reader, store,
};
use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    pin::Pin,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use witty::{Cx, Problem, host::Item};
use witty_bluray::{
    Disc, Ranking,
    heuristics::{RankOptions, SecondOpinionReport},
    index::ObjectKind,
    mpls::Playlist,
    open::open_fs,
    session::{opener, opener_with_java, scrambled},
};
use witty_disc_fs::DiscFs;

/// The engine that gives the rankings, as a kept ranking names it. A new version ranks again.
pub const ENGINE: &str = concat!("wittybluray ", env!("CARGO_PKG_VERSION"));

/// The item kinds that are this module's discs.
pub const KINDS: &[&str] = &["bluray-iso", "bluray-folder"];

/// How much of a ranking is kept.
pub const RANK_CANDIDATES: usize = 16;
const RANK_REASONS: usize = 6;
const RANK_EPISODES: usize = 99;
const RANK_NOTES: usize = 12;
/// The most playlists a page keeps the chapters and streams of. A page lists a few dozen; this bounds what one
/// kept analysis holds (about a kilobyte a playlist, and 32 are kept) on a disc padded with thousands of playlists.
const MAX_TITLES: usize = 4096;

/// What the page needs asked of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Want {
    /// The disc's page: playlists with chapters, menus.
    pub page: bool,
}

/// The disc engine, as the module uses it.
pub trait Engine: Send + Sync {
    /// What the engine says of a Blu-ray item: kept, so a disc is ranked once.
    fn disc(&self, item: &Item, want: Want) -> impl Future<Output = Result<DiscInfo, Problem>> + Send;
    /// Has the ranking worked out again, for an administrator. `second` asks for a libbluray's second opinion.
    fn rank_again(&self, item: &Item, second: bool) -> impl Future<Output = Result<DiscInfo, Problem>> + Send;
    /// Whether the setting `libbluray` is on.
    fn second_enabled(&self) -> impl Future<Output = bool> + Send;
    /// Whether a libbluray can be asked, its version, or why not (the setting aside): what the `libbluray`
    /// process said lately, asked again when `fresh` or when nothing recent is known.
    fn second_found(&self, fresh: bool) -> impl Future<Output = SecondState> + Send;
}

/// How many analyses are kept in memory: the discs people are looking at, so their pages open at once.
const KEPT: usize = 32;

static ANALYSES: LazyLock<Cache<DiscInfo>> = LazyLock::new(|| Cache::new(KEPT));

/// Discs read at once: two when there are two cores, so a library's first visits don't wait in a line. Each
/// reading may hold up to 56 MiB (tests/memory_budget.rs), and two fit the 128 MB main declares.
static ANALYSING: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 2)));

/// A disc whose ranking failed isn't asked about again for a while: every visit to its page would otherwise read
/// it again. A new version of the module, or an administrator's "Rank again", asks at once.
const RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
/// The most failed discs remembered: a few dozen bytes each. Past it the expired ones go, then all of them, so an
/// unreadable library costs at most a read of each disc every `RETRY_AFTER`.
const MAX_FAILURES: usize = 1024;

static FAILURES: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn failed_lately(key: &str) -> Option<String> {
    let mut f = FAILURES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match f.get(key) {
        Some((at, why)) if at.elapsed() < RETRY_AFTER => Some(why.clone()),
        Some(_) => {
            f.remove(key);
            None
        }
        None => None,
    }
}

fn failed(key: &str, why: &str) {
    let mut f = FAILURES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if f.len() >= MAX_FAILURES {
        f.retain(|_, (at, _)| at.elapsed() < RETRY_AFTER);
        if f.len() >= MAX_FAILURES {
            f.clear();
        }
    }
    f.insert(key.to_owned(), (Instant::now(), why.to_owned()));
}

/// Forgets what was kept in memory of a disc (after it was ranked again or its item went).
pub fn forget_analysis(item: &Item) {
    let k = key(item);
    ANALYSES.forget(&k);
    FAILURES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&k);
}

/// The engine of this process.
pub struct Real<'a>(pub &'a Cx);

/// The disc's key: what it is made of and when the host says it changed, and the engine.
pub fn key(item: &Item) -> String {
    let files: Vec<(i64, &str, i64)> =
        item.files.iter().map(|f| (f.index, if f.path.is_empty() { f.name.as_str() } else { f.path.as_str() }, f.size)).collect();
    // When it was added, in milliseconds since 1970: a number, so the key is the same whatever prints dates.
    let added = item.added.map(|t| t.as_millisecond().to_string()).unwrap_or_default();
    disckey::of_item(&item.id, &files, &added, ENGINE)
}

/// A short name for a key, as a kept ranking holds it: 64-bit FNV-1a, in hex. A kept digest must come out the
/// same in every build and on every machine, which std's `Hasher`s don't promise, so the hash is written out.
pub fn digest(key: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn refused(e: impl std::fmt::Display) -> Problem {
    Problem::new(422, "WB0422", "This disc can't be read", e.to_string())
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Real<'_> {
    /// The analysis of a disc: from memory, or from the store when the page isn't wanted, or by reading it.
    async fn get(&self, item: &Item, want: Want, second: bool, again: bool) -> Result<DiscInfo, Problem> {
        let k = key(item);
        if again {
            forget_analysis(item);
        } else {
            if let Some(i) = ANALYSES.get(&k) {
                return Ok(strip(i, want));
            }
            if let Some(why) = failed_lately(&k) {
                return Err(refused(why));
            }
            if !want.page
                && let Ok(Some(kept)) = store::kept(&CxServer(self.0), &item.id, ENGINE, &digest(&k)).await
            {
                return Ok(from_kept(kept));
            }
        }
        let _one = ANALYSING.acquire().await.map_err(|e| refused(e.to_string()))?;
        if !again && let Some(i) = ANALYSES.get(&k) {
            return Ok(strip(i, want));
        }
        let host = self.0.host().clone();
        let rt = tokio::runtime::Handle::current();
        let it = item.clone();
        let read = tokio::task::spawn_blocking(move || -> Result<DiscInfo, String> {
            let fs = reader::open_item(&host, &rt, &it).map_err(|e| e.to_string())?;
            let ask: &Asker = &crate::libbluray_link::second_opinion;
            analyze(fs, &it.title, second.then_some(ask)).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| refused(format!("the analysis stopped: {e}")))?;
        let info = match read {
            Ok(i) => i,
            Err(why) => {
                failed(&k, &why);
                return Err(refused(why));
            }
        };
        ANALYSES.put(&k, info.clone());
        if let Some(rank) = &info.rank {
            let kept = store::Kept {
                engine: ENGINE.into(),
                disc: digest(&k),
                label: info.label.clone(),
                runtime_sec: info.runtime_sec,
                rank: rank.clone(),
            };
            // Keeping it is only a saving of work: a store that says no is no reason to refuse the page.
            let _ = store::keep(&CxServer(self.0), &item.id, &kept).await;
        }
        Ok(strip(info, want))
    }
}

fn strip(mut i: DiscInfo, want: Want) -> DiscInfo {
    if !want.page {
        i.page = None;
        i.kit = None;
    }
    i
}

/// What a kept ranking says of its disc, without the page.
pub fn from_kept(k: store::Kept) -> DiscInfo {
    DiscInfo {
        kind: "bluray".into(),
        label: k.label,
        runtime_sec: k.runtime_sec,
        engine_main: k.rank.main,
        scrambled: k.rank.protected,
        rank: Some(k.rank),
        ..Default::default()
    }
}

impl Engine for Real<'_> {
    async fn disc(&self, item: &Item, want: Want) -> Result<DiscInfo, Problem> {
        self.get(item, want, false, false).await
    }

    async fn rank_again(&self, item: &Item, second: bool) -> Result<DiscInfo, Problem> {
        self.get(item, Want::default(), second, true).await
    }

    async fn second_enabled(&self) -> bool {
        self.0.host().get_settings().await.is_ok_and(|s| crate::prefs::Prefs::from_settings(&s).libbluray)
    }

    async fn second_found(&self, fresh: bool) -> SecondState {
        crate::libbluray_link::availability(self.0.host_as_module(), fresh).await
    }
}

/// A playlist number as the engine gives it (five digits from its file name, so never negative).
fn ttn(n: i32) -> u32 {
    n.unsigned_abs()
}

/// The first `n` texts of a list that say something, trimmed.
fn first_texts(list: &[String], n: usize) -> Vec<String> {
    list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).take(n).map(str::to_owned).collect()
}

/// Puts a disc's ranking in the kept form ([`Rank`]), with what a libbluray's second opinion said;
/// `note` says why there is none when one was asked for and none was had.
pub fn rank_of(r: &Ranking, d: &Disc, scrambled: bool, note: Option<&str>) -> Rank {
    let mut why = first_texts(&r.why, RANK_REASONS + 1).into_iter();
    let mut out = Rank {
        engine: ENGINE.into(),
        main: r.main.map(ttn),
        confidence: r.confidence,
        level: r.confidence_label.clone(),
        why: why.next().unwrap_or_default(),
        reasons: why.collect(),
        play_all: r.play_all.map(ttn),
        decoys: count(r.decoys.len()),
        warnings: first_texts(&r.warnings, RANK_NOTES),
        protected: scrambled,
        at: now(),
        ..Default::default()
    };
    let decoy: BTreeSet<i32> = r.decoys.iter().copied().collect();
    let mut listed = 0usize;
    for c in &r.candidates {
        // A menu's background is nothing to choose as the film.
        if decoy.contains(&c.playlist_num) || c.class == "decoy" || c.class == "menu" {
            continue;
        }
        listed += 1;
        if out.candidates.len() >= RANK_CANDIDATES {
            continue;
        }
        if Some(ttn(c.playlist_num)) != out.main && out.runner_up.is_none() {
            out.runner_up = Some(ttn(c.playlist_num));
        }
        out.candidates.push(Candidate {
            ttn: ttn(c.playlist_num),
            duration_sec: c.duration,
            chapters: c.chapters.unsigned_abs(),
            class: c.class.clone(),
            score: c.score,
            decoy: false,
            reasons: first_texts(&c.reasons, 3),
        });
    }
    out.hidden = count(listed.saturating_sub(out.candidates.len()));
    for e in r.editions.iter().take(RANK_CANDIDATES) {
        out.versions.push(Version {
            kind: "edition".into(),
            ttn: ttn(e.playlist),
            angle: 0,
            duration_sec: e.duration,
            label: e.label.clone(),
            main: e.main,
        });
    }
    for e in r.episodes.iter().take(RANK_EPISODES) {
        out.episodes.push(Episode {
            index: e.index.unsigned_abs(),
            last: if e.last > e.index { e.last.unsigned_abs() } else { 0 },
            ttn: ttn(e.playlist),
            duration_sec: e.duration,
            ..Default::default()
        });
    }
    // No playlist per episode: the parts of the playlist that plays them all are the episodes. That playlist is
    // the play-all one, or with none the film itself, when the engine found it made of episode-length clips.
    if let Some(whole) = r.play_all.or(r.main)
        && out.episodes.is_empty()
    {
        for p in r.play_all_parts.iter().take(RANK_EPISODES) {
            out.episodes.push(Episode {
                index: p.index.unsigned_abs(),
                ttn: ttn(whole),
                duration_sec: p.duration,
                start_sec: p.start,
                item: p.first_item.unsigned_abs(),
                part: true,
                ..Default::default()
            });
        }
    }
    for name in &d.from_backup {
        out.repair_count += 1;
        if out.repairs.len() < RANK_NOTES {
            out.repairs.push(format!("{name} was read from the disc's backup copy"));
        }
    }
    for n in &d.notes {
        out.repair_count += 1;
        if out.repairs.len() < RANK_NOTES {
            out.repairs.push(n.clone());
        }
    }
    // The worst first: what can't play, then what plays differently.
    let found = d.consistency();
    for sev in ["error", "warn"] {
        for x in found.iter().filter(|x| x.severity == sev) {
            out.issue_count += 1;
            if out.issues.len() < RANK_NOTES {
                out.issues.push(Issue {
                    severity: x.severity.clone(),
                    kind: x.kind.clone(),
                    ttn: u32::try_from(x.playlist).ok(),
                    what: x.what.clone(),
                });
            }
        }
    }
    if let Some(so) = &r.second_opinion {
        out.second_opinion = Some(second_of(so));
    } else if let Some(n) = note {
        out.second_opinion = Some(SecondOpinion { note: n.to_owned(), ..Default::default() });
    }
    out
}

/// A second opinion as the ranking keeps it: who gave it, whether it agrees on the film, and the first
/// differences in words.
pub fn second_of(so: &SecondOpinionReport) -> SecondOpinion {
    let differences: Vec<String> = so
        .disagreements
        .iter()
        .take(RANK_NOTES)
        .map(|x| {
            let place = x.playlist.map_or_else(|| "disc".to_owned(), |n| format!("playlist {n:05}"));
            let note = if x.note.trim().is_empty() { String::new() } else { format!(" ({})", x.note.trim()) };
            format!("{place} {}: WittyBluray {}, libbluray {}{note}", x.field, x.ours, x.theirs)
        })
        .collect();
    let more = count(so.disagreements.len() - differences.len()) + so.more.unsigned_abs();
    SecondOpinion { source: so.source.clone(), agrees: so.agrees_on_main, main: so.main.map(ttn), differences, more, note: String::new() }
}

/// A count of things a disc has, which never comes near `u32::MAX`.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// A playlist as the page shows it (`discPageBluray`).
pub fn title_of(d: &Disc, pl: &Playlist) -> Title {
    let mut t = Title {
        ttn: ttn(pl.number),
        duration_sec: d.playlist_duration(pl),
        angles: 1,
        wide: true,
        chapters: pl
            .chapters()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, c)| Chapter { n: count(i + 1), start: c.start, label: String::new() })
            .collect(),
        ..Default::default()
    };
    if let Some(it) = pl.items.first() {
        t.angles = count(it.angles.len()).max(1);
        t.audio = it.audio.iter().map(|a| format!("{} {}", a.lang, a.coding_name()).trim().to_owned()).collect();
        t.subtitles = it.pg.iter().map(|s| s.lang.clone()).collect();
    }
    t
}

/// Whether a playlist is worth a place on the page: video, ten seconds or more, and not a menu's loop.
fn worth_listing(d: &Disc, pl: &Playlist) -> bool {
    let Some(it) = pl.items.first() else { return false };
    let dur = d.playlist_duration(pl);
    !it.video.is_empty() && dur >= 10.0 && (it.ig.is_empty() || dur >= 600.0)
}

/// What the page is made of (`discPageBluray`): the extras are every playlist `witty_bluray::titles` calls a bonus feature, so
/// a disc with a thousand decoy playlists lists none of them.
pub fn kit_of(d: &Disc, rank: &Rank, ranking: &Ranking) -> PageKit {
    let mut kit = PageKit { engine_main: rank.main, hidden: rank.hidden + rank.decoys, ..Default::default() };
    let add = |kit: &mut PageKit, n: u32| {
        if kit.titles.contains_key(&n) || kit.titles.len() >= MAX_TITLES {
            return;
        }
        if let Some(pl) = i32::try_from(n).ok().and_then(|n| d.playlist(n)).filter(|pl| worth_listing(d, pl)) {
            kit.titles.insert(n, title_of(d, pl));
            if d.playlist_duration(pl) >= 30.0 || Some(n) == rank.main {
                kit.chooseable.insert(n);
            }
        }
    };
    for c in &rank.candidates {
        add(&mut kit, c.ttn);
    }
    if let Some(main) = rank.main {
        add(&mut kit, main);
    }
    for pl in d.sorted_playlists() {
        add(&mut kit, ttn(pl.number));
    }
    // Every bonus feature, however many. The engine's pick is one of them when someone chooses another film (the
    // page leaves the film itself out).
    for (n, facts) in witty_bluray::titles::facts(d, ranking) {
        let Ok(n) = u32::try_from(n) else { continue };
        let Some(title) = kit.titles.get_mut(&n) else { continue };
        title.disc_name = facts.disc_name.unwrap_or_default();
        if facts.bonus || (Some(n) == rank.main && title.duration_sec >= witty_bluray::titles::BONUS_MIN_SEC) {
            kit.listed.push(n);
        }
    }
    if d.index.top_menu.kind != ObjectKind::None {
        kit.menus = vec![Menu { kind: "title".into(), vts: 0, label: "Top menu".into() }];
    }
    kit
}

/// Asks a libbluray for its reading of a disc (in the module, [`crate::libbluray_link::second_opinion`]), or
/// says why it can't.
pub type Asker = dyn Fn(&Disc) -> Result<witty_bluray::heuristics::SecondOpinion, String> + Sync;

/// Whether a disc's sampled video looks encrypted, before it is opened.
pub fn scrambled_fs(fs: &dyn DiscFs) -> bool {
    scrambled(fs)
}

/// What the engine says of an opened disc: the ranking and the page's parts. An encrypted disc is still read
/// for its structure (playlists and clip information are never encrypted, and reading them decrypts nothing),
/// but nothing of it plays, so it has no page. With `second`, a libbluray's second opinion is asked for and
/// weighed in the ranking.
pub fn analyze(fs: Box<dyn DiscFs>, title: &str, second: Option<&Asker>) -> Result<DiscInfo, witty_bluray::Error> {
    let looks = scrambled(fs.as_ref());
    let d = open_fs(fs)?;
    let scrambled = looks || d.encrypted;
    let mut opt = RankOptions::default();
    let mut note = None;
    if let Some(ask) = second {
        // Nothing but this project's own reader looks at an encrypted disc, or one with an AACS or BD+ folder
        // (BLU-050): it is refused here, before anything is asked.
        if scrambled || witty_bluray::libbluray::allowed(&d).is_err() {
            note = Some(crate::libbluray_link::ENCRYPTED.to_owned());
        } else {
            match ask(&d) {
                Ok(so) => opt.second_opinion = Some(so),
                Err(why) => note = Some(why),
            }
        }
    }
    let r = d.analyze(&opt);
    let rank = rank_of(&r, &d, scrambled, note.as_deref());
    let main = if r.candidates.is_empty() { None } else { rank.main };
    let runtime = r.candidate(r.main).map_or(0.0, |c| c.duration);
    let label = if d.label.trim().is_empty() { title.trim().to_owned() } else { d.label.trim().to_owned() };
    let mut info = DiscInfo {
        kind: "bluray".into(),
        label,
        runtime_sec: runtime,
        engine_main: main,
        scrambled,
        rank: Some(Rank { main, ..rank }),
        ..Default::default()
    };
    if !scrambled && let Some(rank) = &info.rank {
        let kit = Arc::new(kit_of(&d, rank, &r));
        info.page = Some(kit.page(main));
        info.kit = Some(kit);
    }
    let _ = d.close();
    Ok(info)
}

/// What the module tells `witty-disc-routes`: its discs, its engine's opener, how its settings become a
/// session's preferences, how a playlist's bytes become a stream, the limits (16 open, 4 per account, a disc
/// left alone for 30 minutes is closed), and that a disc's saved settings set its play route again.
pub fn disc_config() -> witty_disc_routes::Config {
    witty_disc_routes::Config {
        module: "wittybluray",
        kinds: KINDS,
        opener: session_opener(),
        prefs: Arc::new(session_prefs),
        streamer: Arc::new(HostStream),
        // The names an administrator gave, from the store this module and the disc-names view share.
        labels: witty_disc_routes::StoredLabels::shared(),
        limits: witty_disc_routes::Limits::default(),
        // A saved setting reaches the item at once, not at the next scan.
        settings_saved: Some(Arc::new(|cx, item, own| Box::pin(async move { crate::scan::saved(&cx, &item, &own).await }))),
        // The film an administrator chose is the main title everywhere a disc plays.
        main_title: Some(Arc::new(|cx, item| {
            Box::pin(async move { Ok(store::choice(&CxServer(&cx), &item).await?.map(|c| i64::from(c.ttn))) })
        })),
        open_files: None,
    }
}

/// The disc routes `witty-disc-routes` serves for this module.
pub fn disc_routes() -> witty::web::Router {
    witty_disc_routes::routes_of(disc_config(), DISCS.clone())
}

/// The discs people have open, which the routes serve and a change of someone's limits may close.
static DISCS: std::sync::LazyLock<Arc<witty_disc_routes::Discs>> =
    std::sync::LazyLock::new(|| Arc::new(witty_disc_routes::Discs::new(witty_disc_routes::Limits::default())));

/// `user.limits.changed`: a person's open discs that they may no longer see are closed, and their streams ended.
pub async fn limits_changed(cx: Cx, event: witty::module::Event) -> Result<(), Problem> {
    let person = event.data.get("user").and_then(|v| v.as_str()).unwrap_or_default();
    DISCS.limits_changed(&cx, person).await
}

/// The module's settings as a session's preferences (the viewer's own choices of language and screen are laid
/// over them by the routes).
pub fn session_prefs(s: &witty::host::Settings) -> witty_disc_session::Prefs {
    crate::prefs::Prefs::from_settings(s).session()
}

/// Opens a disc: with its Java programs running when the `bdj` setting is on, else from its playlists.
/// Java runs in the module's `bdj` process, never in this one (see [`crate::java_link`]): this process puts the
/// disc's program files in the data folder, and the session reaches Java over the link.
pub fn session_opener() -> witty_disc_session::Opener {
    let plain = opener();
    Arc::new(move |fs, drive, prefs| {
        if prefs.bdj
            && let Some(dir) = witty::data()
        {
            let launcher = witty_bluray::bdj::RemoteJava::new(dir, Arc::new(crate::java_link::SocketLink));
            return opener_with_java(Arc::new(launcher))(fs, drive, prefs);
        }
        plain(fs, drive, prefs)
    })
}

/// What the host's `transcode` is asked for (its JSON, as the host's API has it; `media` is the session's own).
pub fn transcode_body(item: &str, media: &witty_disc_session::Media, o: &witty_disc_routes::StreamOptions) -> serde_json::Value {
    let mut body = serde_json::json!({
        "item": item,
        "profile": "video-hls",
        "media": media,
        "output": {"format": "hls", "to": "stream"},
    });
    if o.start > 0.0 {
        body["start"] = o.start.into();
    }
    if o.length > 0.0 {
        body["length"] = o.length.into();
    }
    if o.audio != 0 {
        body["audio"] = format!("{}", o.audio).into();
    }
    if !o.aspect.is_empty() {
        body["aspect"] = o.aspect.clone().into();
    }
    if o.angle > 0 {
        body["angle"] = o.angle.into();
    }
    if o.deinterlace {
        body["deinterlace"] = true.into();
    }
    if o.low_power {
        body["lowPower"] = true.into();
    }
    if o.max_height > 0 {
        body["maxHeight"] = o.max_height.into();
    }
    if o.audio_first {
        body["media"]["audioFirst"] = true.into();
    }
    if o.front_only {
        body["media"]["frontOnly"] = true.into();
    }
    if o.hdr && !o.hdr_as.is_empty() {
        body["hdr"] = o.hdr_as.clone().into();
    }
    witty_disc_routes::put_seconds(&mut body);
    body
}

/// The still of a playlist at `at`: the file it is kept under in the module's data folder. It is of the film alone,
/// and a JPEG has the ordinary range, so an HDR picture is made normal.
pub fn still_body(item: &str, media: &witty_disc_session::Media, at: f64, file: &str) -> serde_json::Value {
    let film = witty_disc_session::Media { second_audio: None, second_video: None, ..media.clone() };
    let mut body = serde_json::json!({
        "item": item,
        "profile": "video-hls",
        "media": film,
        "start": at,
        "still": true,
        "maxHeight": 360,
        "output": {"format": "jpeg", "to": format!("data:{file}")},
    });
    if media.hdr {
        body["hdr"] = "normal".into();
    }
    body
}

fn no_picture() -> Problem {
    Problem::new(404, "WB0506", "No picture of this chapter", "every frame tried was of one colour")
}

/// The seconds a chapter's picture is tried at, the first that shows something being kept: a little after the chapter
/// begins, then further on, never past the end of what plays.
pub fn still_times(at: f64, duration: f64) -> Vec<f64> {
    let last = if duration > 1.0 { duration - 0.5 } else { f64::MAX };
    let mut times: Vec<f64> = [4.0, 12.0, 30.0].iter().map(|later| (at + later).min(last).max(0.0)).collect();
    times.dedup();
    times
}

/// Whether nearly every dot of this JPEG is the same colour: black, white or a fade between scenes. What can't be read
/// is taken as a picture.
pub fn one_colour(jpeg: &[u8]) -> bool {
    let options = zune_jpeg::zune_core::options::DecoderOptions::default().set_max_width(4096).set_max_height(4096);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(zune_jpeg::zune_core::bytestream::ZCursor::new(jpeg), options);
    let Ok(dots) = decoder.decode() else { return false };
    let parts = decoder.output_colorspace().map_or(3, |c| c.num_components());
    same_nearly(&dots, parts)
}

/// Whether at most one dot in a hundred is far from the average colour.
pub fn same_nearly(dots: &[u8], parts: usize) -> bool {
    if parts == 0 || dots.len() < parts {
        return false;
    }
    let count = dots.len() / parts;
    let mut mean = vec![0u64; parts];
    for dot in dots.chunks_exact(parts) {
        for (m, v) in mean.iter_mut().zip(dot) {
            *m += u64::from(*v);
        }
    }
    let far =
        dots.chunks_exact(parts).filter(|dot| dot.iter().zip(&mean).any(|(v, m)| u64::from(*v).abs_diff(m / count as u64) > 16)).count();
    far <= count / 100
}

/// Where a picture is kept in the data folder: the same picture is the same file (a media's token names its
/// playlist, angle and audio, and the second says which chapter), so a chapter's picture is made once.
pub fn still_name(item: &str, media: &witty_disc_session::Media, at: f64) -> String {
    let clean = |s: &str| s.replace(['/', '\\', ':', '.'], "_");
    format!("thumbs/{}/{}-{}-v2.jpg", clean(item), clean(&media.token), (at * 1000.0) as i64)
}

/// The body as the SDK's typed request: a field the host's schema doesn't have is caught here, not by
/// the host.
pub fn typed(body: serde_json::Value) -> Result<witty::host::TranscodeRequest, Problem> {
    serde_json::from_value(body).map_err(|e| Problem::new(500, "WB0505", "A transcode request the SDK doesn't know", e.to_string()))
}

/// Makes a playlist's bytes into a stream through the host's `transcode`.
struct HostStream;

impl witty_disc_routes::Streamer for HostStream {
    fn stream<'a>(
        &'a self,
        cx: &'a Cx,
        item: &'a str,
        media: &'a witty_disc_session::Media,
        opts: witty_disc_routes::StreamOptions,
    ) -> Pin<Box<dyn Future<Output = Result<witty_disc_routes::Stream, Problem>> + Send + 'a>> {
        Box::pin(async move { witty_disc_routes::transcode(cx, media, &opts, |m, o| typed(transcode_body(item, m, o))).await })
    }

    fn still<'a>(&'a self, cx: &'a Cx, item: &'a str, media: &'a witty_disc_session::Media, at: f64) -> witty_disc_routes::Picture<'a> {
        Box::pin(async move {
            let Some(dir) = witty::data() else {
                return Err(Problem::new(501, "WB0503", "No place to keep pictures", "the module has no data folder"));
            };
            let name = still_name(item, media, at);
            let path = dir.join(&name);
            if let Ok(b) = tokio::fs::read(&path).await {
                return Ok(b);
            }
            // A chapter often begins on black or on a cut, so the picture is taken a little after; a frame of one
            // colour is not kept, and a few later ones are tried before there is no picture at all.
            let nothing = path.with_extension("none");
            if tokio::fs::try_exists(&nothing).await.unwrap_or(false) {
                return Err(no_picture());
            }
            for when in still_times(at, media.duration) {
                let mut ask = typed(still_body(item, media, when, &name))?;
                let mut made = cx.host().transcode(&ask).await;
                if ask.hdr.is_some() && made.as_ref().is_err_and(|p| p.code == "WM4061") {
                    // A host that can't map the range makes the picture as it is.
                    ask.hdr = None;
                    made = cx.host().transcode(&ask).await;
                }
                made?;
                let picture =
                    tokio::fs::read(&path).await.map_err(|e| Problem::new(502, "WB0504", "The picture wasn't made", e.to_string()))?;
                if !one_colour(&picture) {
                    return Ok(picture);
                }
                let _ = tokio::fs::remove_file(&path).await;
            }
            let _ = tokio::fs::write(&nothing, b"").await;
            Err(no_picture())
        })
    }
}

/// Finds out whether the module's Java can run a disc's programs.
pub trait JavaCheck: Send + Sync {
    /// Its version, or why it can't be used.
    fn check(&self) -> impl Future<Output = Result<String, String>> + Send;
}

/// The Java that would run: the package's. What it said is believed for five minutes: probing starts a program.
pub struct RealJava;

type JavaAnswer = Result<String, String>;
static JAVA_SAID: LazyLock<Mutex<Option<(Instant, JavaAnswer)>>> = LazyLock::new(|| Mutex::new(None));

/// What was wrong, without where Java or the module's data folder is on the server's disk.
pub fn without_places(why: &str, java: &str, data: &str) -> String {
    let mut out = why.to_owned();
    // The program's folder too: Java names its own files in what it prints.
    let home = std::path::Path::new(java).parent().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default();
    for (place, name) in [(java, "Java"), (home.as_str(), "Java's folder"), (data, "the data folder")] {
        if place.len() > 1 {
            out = out.replace(place, name);
        }
    }
    out
}

impl JavaCheck for RealJava {
    async fn check(&self) -> JavaAnswer {
        if let Some((at, said)) = JAVA_SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
            && at.elapsed() < Duration::from_secs(5 * 60)
        {
            return said.clone();
        }
        // Java is tried where it would run: in the `bdj` process.
        let said = tokio::task::spawn_blocking(move || {
            let Some(dir) = witty::data() else {
                return Err("The module has no data folder to try Java in.".to_owned());
            };
            let data = dir.display().to_string();
            match witty_bluray::bdj::RemoteJava::new(dir, Arc::new(crate::java_link::SocketLink)).probe() {
                Ok(p) if p.cant_run.is_empty() => Ok(p.version),
                Ok(p) => Err(without_places(&p.cant_run, &p.path, &data)),
                Err(e) => Err(without_places(&e, "", &data)),
            }
        })
        .await
        .unwrap_or_else(|e| Err(format!("Java couldn't be tried: {e}")));
        *JAVA_SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Instant::now(), said.clone()));
        said
    }
}
