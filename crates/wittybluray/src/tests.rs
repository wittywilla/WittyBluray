// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes and store with a stand-in for the host that answers as the Host API does, and a
//! stand-in for the engine; and the engine itself on the synthetic discs of `witty_bluray::synth`.

use crate::{
    commands,
    disckey::{self, Cache},
    engine_glue::{self, Engine, Want},
    host::{Server, Who},
    libbluray_link::{ENCRYPTED, OFF},
    model::*,
    prefs::Prefs,
    reader::{Fetch, Reader, open_with},
    routes::{self, ChooseBody, RankBody},
    sections::{self, Rows},
    sources, store,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Mutex},
};
use witty::{
    Problem,
    host::{Item, ItemFile},
    module::SourceRequest,
};
use witty_bluray::libbluray::link::{self, Ask, Said};
use witty_bluray::synth;
use witty_disc_fs::Image;

/// The host: item 7 is a Blu-ray that persons 1 (an administrator) and 2 may see and person 3 may not; item 8 is
/// another module's disc.
#[derive(Default)]
struct Fake {
    who: Option<Who>,
    store: Mutex<BTreeMap<String, Value>>,
}

impl Fake {
    fn as_person(id: &str, admin: bool) -> Self {
        Self { who: Some(Who { id: id.into(), admin }), ..Default::default() }
    }
}

impl Server for Fake {
    fn who(&self) -> Option<Who> {
        self.who.clone()
    }
    async fn item(&self, id: &str) -> Result<Item, Problem> {
        let kind = match id {
            "7" => "bluray-iso",
            "8" => "dvd-iso",
            _ => return Err(Problem::new(404, "WM4001", "No such item", id)),
        };
        if self.who.as_ref().is_some_and(|w| w.id == "3") {
            return Err(Problem::new(404, "WM4001", "No such item", id));
        }
        Ok(Item { id: id.into(), kind: kind.into(), title: "Film".into(), ..Default::default() })
    }
    async fn stored(&self, key: &str) -> Result<Option<Value>, Problem> {
        Ok(self.store.lock().unwrap().get(key).cloned())
    }
    async fn store(&self, key: &str, value: Value) -> Result<(), Problem> {
        self.store.lock().unwrap().insert(key.into(), value);
        Ok(())
    }
    async fn forget(&self, key: &str) -> Result<(), Problem> {
        self.store.lock().unwrap().remove(key);
        Ok(())
    }
    async fn keys(&self, prefix: &str) -> Result<Vec<String>, Problem> {
        Ok(self.store.lock().unwrap().keys().filter(|k| k.starts_with(prefix)).cloned().collect())
    }
}

fn title(ttn: u32, secs: f64, chapters: &[(u32, f64)]) -> Title {
    Title {
        ttn,
        duration_sec: secs,
        chapters: chapters.iter().map(|&(n, start)| Chapter { n, start, label: String::new() }).collect(),
        angles: 1,
        wide: true,
        ..Default::default()
    }
}

/// An engine that knows one disc, 7.
struct Fixed;

impl Fixed {
    fn info(want: Want) -> DiscInfo {
        let kit = PageKit {
            titles: BTreeMap::from([(2, title(2, 5400.0, &[(1, 0.0), (2, 600.0)])), (1, title(1, 300.0, &[]))]),
            listed: vec![1],
            chooseable: BTreeSet::from([1, 2]),
            menus: vec![Menu { kind: "title".into(), vts: 0, label: "Top menu".into() }],
            engine_main: Some(2),
            hidden: 3,
        };
        DiscInfo {
            kind: "bluray".into(),
            engine_main: Some(2),
            runtime_sec: 5400.0,
            rank: Some(Rank {
                engine: engine_glue::ENGINE.into(),
                main: Some(2),
                confidence: 0.9,
                level: "high".into(),
                why: "Title 2 is the film.".into(),
                runner_up: Some(1),
                play_all: None,
                decoys: 3,
                candidates: vec![
                    Candidate { ttn: 2, duration_sec: 5400.0, chapters: 12, class: "main".into(), ..Default::default() },
                    Candidate { ttn: 1, duration_sec: 300.0, class: "extra".into(), ..Default::default() },
                ],
                ..Default::default()
            }),
            page: want.page.then(|| kit.page(Some(2))),
            kit: Some(Arc::new(kit)),
            ..Default::default()
        }
    }
}

/// What a libbluray that agrees says, as the ranking keeps it.
fn agreeing() -> SecondOpinion {
    SecondOpinion { source: "libbluray 1.3.4".into(), agrees: true, main: Some(2), ..Default::default() }
}

/// Why there may be no second opinion.
const UNREACHED: &str = "the libbluray process couldn't be reached";

/// What the module knows of libbluray when its process can't be asked.
fn not_reached() -> SecondState {
    SecondState { reason: UNREACHED.into(), ..Default::default() }
}

impl Engine for Fixed {
    async fn disc(&self, _: &Item, want: Want) -> Result<DiscInfo, Problem> {
        Ok(Self::info(want))
    }
    async fn rank_again(&self, _: &Item, second: bool) -> Result<DiscInfo, Problem> {
        let mut i = Self::info(Want::default());
        if second && let Some(r) = i.rank.as_mut() {
            r.second_opinion = Some(agreeing());
        }
        Ok(i)
    }
    async fn second_enabled(&self) -> bool {
        false
    }
    async fn second_found(&self, _: bool) -> SecondState {
        not_reached()
    }
}

/// The disc engine of [`Fixed`] with the setting and the library as a test says, and what it was asked.
struct Asked {
    enabled: bool,
    found: SecondState,
    /// Each `rank_again`'s `second`, and each time the library was looked for.
    ranked: Mutex<Vec<bool>>,
    looked: Mutex<usize>,
}

impl Asked {
    fn new(enabled: bool, found: SecondState) -> Self {
        Self { enabled, found, ranked: Mutex::default(), looked: Mutex::default() }
    }
}

impl Engine for Asked {
    async fn disc(&self, i: &Item, want: Want) -> Result<DiscInfo, Problem> {
        Fixed.disc(i, want).await
    }
    async fn rank_again(&self, i: &Item, second: bool) -> Result<DiscInfo, Problem> {
        self.ranked.lock().unwrap().push(second);
        Fixed.rank_again(i, second).await
    }
    async fn second_enabled(&self) -> bool {
        self.enabled
    }
    async fn second_found(&self, _: bool) -> SecondState {
        *self.looked.lock().unwrap() += 1;
        self.found.clone()
    }
}

/// An engine that can't read the disc.
struct Absent;

impl Engine for Absent {
    async fn disc(&self, _: &Item, _: Want) -> Result<DiscInfo, Problem> {
        Err(Problem::new(422, "WB0422", "can't read", "no BDMV"))
    }
    async fn rank_again(&self, _: &Item, _: bool) -> Result<DiscInfo, Problem> {
        Err(Problem::new(422, "WB0422", "can't read", "no BDMV"))
    }
    async fn second_enabled(&self) -> bool {
        false
    }
    async fn second_found(&self, _: bool) -> SecondState {
        not_reached()
    }
}

fn names(titles: &[(&str, &str)], chapters: &[(&str, &str, &str)]) -> Labels {
    let mut l = Labels::default();
    for (k, v) in titles {
        l.titles.insert((*k).into(), (*v).into());
    }
    for (t, k, v) in chapters {
        l.chapters.entry((*t).into()).or_default().insert((*k).into(), (*v).into());
    }
    l
}

// TestLabelsClean
#[tokio::test]
async fn labels_clean() {
    let l = names(&[("1", " a "), ("x", "b"), ("2", &"é".repeat(300))], &[("1", "1", ""), ("1", "2", "c"), ("y", "1", "d")]).clean();
    assert_eq!(l.titles.len(), 2);
    assert_eq!(l.titles["1"], "a");
    assert_eq!(l.titles["2"].chars().count(), MAX_LABEL);
    assert_eq!(l.chapters.len(), 1);
    assert_eq!(l.chapters["1"]["2"], "c");
    let s = Fake::default();
    store::set_labels(&s, "7", &l).await.unwrap();
    let got = store::labels(&s, "7").await.unwrap();
    assert_eq!(got.titles["1"], "a");
    assert_eq!(got.chapters["1"]["2"], "c");
    // One store with WittyDisc's disc-names view and the player's chapter names: the same key, read as its names.
    let kept = s.store.lock().unwrap().get(&witty_disc_routes::names_key("7")).cloned().expect("kept under the shared key");
    let shared: witty_disc_routes::DiscNames = serde_json::from_value(kept).unwrap();
    assert_eq!((shared.titles, shared.chapters), (got.titles.clone(), got.chapters.clone()));
    let none = store::labels(&s, "8").await.unwrap();
    assert!(none.titles.is_empty() && none.chapters.is_empty());
    // Empty names remove: nothing is kept for a disc with none.
    store::set_labels(&s, "7", &names(&[("1", " ")], &[])).await.unwrap();
    assert!(s.store.lock().unwrap().is_empty());
}

// TestPageWithItsNames
#[tokio::test]
async fn page_with_its_names() {
    let admin = Fake::as_person("1", true);
    let viewer = Fake::as_person("2", false);
    let outsider = Fake::as_person("3", false);
    let body = names(&[("1", "  Making of "), ("x", "no")], &[("2", "2", "The dragon"), ("2", "1", "")]);
    assert_eq!(routes::do_labels(&viewer, "7", body.clone()).await.unwrap_err().status, 403, "a viewer named a playlist");
    let hidden = Fake::as_person("3", true);
    assert_eq!(routes::do_labels(&hidden, "7", body.clone()).await.unwrap_err().status, 404, "a disc the person can't see");
    assert_eq!(routes::do_labels(&admin, "8", body.clone()).await.unwrap_err().status, 404, "another module's disc");
    let _ = routes::do_labels(&admin, "7", body).await.unwrap();
    // The names are the module's own, so every viewer's page has them.
    viewer.store.lock().unwrap().extend(admin.store.lock().unwrap().clone());
    let page = routes::do_page(&viewer, &Fixed, "7").await.unwrap().0;
    assert_eq!(page["main"]["ttn"], 2);
    assert_eq!(page["main"]["chapters"][1]["label"], "The dragon");
    assert_eq!(page["extras"][0]["label"], "Making of");
    assert_eq!(page["hidden"], 3);
    assert_eq!(page["rank"]["why"], "Title 2 is the film.");
    assert_eq!(page["menus"][0]["kind"], "title");
    assert_eq!(routes::do_page(&outsider, &Fixed, "7").await.unwrap_err().status, 404);
    assert_eq!(routes::do_page(&Fake::default(), &Fixed, "7").await.unwrap_err().status, 401);
}

#[tokio::test]
async fn an_encrypted_disc_is_refused_and_an_unreadable_one_says_so() {
    struct Scrambled;
    impl Engine for Scrambled {
        async fn disc(&self, _: &Item, _: Want) -> Result<DiscInfo, Problem> {
            Ok(DiscInfo { scrambled: true, ..Default::default() })
        }
        async fn rank_again(&self, i: &Item, _: bool) -> Result<DiscInfo, Problem> {
            self.disc(i, Want::default()).await
        }
        async fn second_enabled(&self) -> bool {
            true
        }
        async fn second_found(&self, _: bool) -> SecondState {
            panic!("libbluray was looked for for an encrypted disc")
        }
    }
    let s = Fake::as_person("2", false);
    let refused = routes::do_page(&s, &Scrambled, "7").await.unwrap_err();
    assert_eq!(refused.status, 403);
    assert!(refused.detail.contains("encrypted discs aren't supported"), "{}", refused.detail);
    assert_eq!(routes::do_page(&s, &Absent, "7").await.unwrap_err().status, 422);
    assert!(routes::do_analysis(&s, &Scrambled, "7").await.unwrap().0.protected);
    // An administrator is told an encrypted disc isn't compared, and libbluray isn't asked.
    let a = routes::do_analysis(&Fake::as_person("1", true), &Scrambled, "7").await.unwrap().0;
    assert_eq!(a.second_opinion.map(|s| s.reason).as_deref(), Some(ENCRYPTED));
    // An unreadable disc is an analysis with no ranking, and why.
    let a = routes::do_analysis(&s, &Absent, "7").await.unwrap().0;
    assert!(!a.ranked && a.main.is_none() && a.rank.is_none() && a.rank_error.contains("no BDMV"), "{a:?}");
}

// TestAnalysisAndChoice
#[tokio::test]
async fn analysis_and_choice() {
    let admin = Fake::as_person("1", true);
    let viewer = Fake::as_person("2", false);
    let v = routes::do_analysis(&viewer, &Fixed, "7").await.unwrap().0;
    assert!(v.ranked && v.main == Some(2) && !v.can_choose && v.kind == "bluray");
    assert!(v.second_opinion.is_none(), "a viewer is told nothing of a second opinion");
    assert_eq!(routes::do_choose(&viewer, &Fixed, "7", ChooseBody { ttn: Some(1) }).await.unwrap_err().status, 403, "a viewer chose");
    let v = routes::do_choose(&admin, &Fixed, "7", ChooseBody { ttn: Some(1) }).await.unwrap().0;
    assert!(v.main == Some(1) && v.chosen_by == "admin" && v.can_choose);
    let c = v.chosen.clone().unwrap();
    assert_eq!((c.ttn, c.by.as_str(), c.was), (1, "1", Some(2)));
    // A viewer reads the choice but isn't told who chose.
    admin.store.lock().unwrap().clone().into_iter().for_each(|(k, val)| {
        viewer.store.lock().unwrap().insert(k, val);
    });
    let seen = routes::do_analysis(&viewer, &Fixed, "7").await.unwrap().0;
    assert_eq!((seen.main, seen.chosen_by.as_str()), (Some(1), ""));
    // The page's film follows the choice.
    let page = routes::do_page(&viewer, &Fixed, "7").await.unwrap().0;
    assert_eq!(page["main"]["ttn"], 1);
    assert_eq!(page["rank"]["chosen"], 1);
    let v = routes::do_clear_choice(&admin, &Fixed, "7").await.unwrap().0;
    assert!(v.main == Some(2) && v.chosen.is_none());
    assert_eq!(serde_json::to_value(&v).unwrap()["chosen"], Value::Null);
    let _ = routes::do_rank(&admin, &Fixed, "7", RankBody::default()).await.unwrap();
    assert_eq!(routes::do_rank(&viewer, &Fixed, "7", RankBody::default()).await.unwrap_err().status, 403);
    // The page's commands answer with an Answer: done, or the field's message.
    let cmd = |params: Value| witty::module::CommandRequest {
        screen: "item".into(),
        item: Some("7".into()),
        params: serde_json::from_value(params).unwrap(),
        ..Default::default()
    };
    let refresh = json!({"refresh": true});
    let a = commands::run(&admin, &Fixed, "choose", &cmd(json!({"ttn": 1}))).await.unwrap();
    assert_eq!(serde_json::to_value(&a).unwrap(), refresh);
    let a = commands::run(&admin, &Fixed, "choose", &cmd(json!({"ttn": "9"}))).await.unwrap();
    assert_eq!(serde_json::to_value(&a).unwrap()["errors"]["ttn"], "This disc has no such playlist.");
    let a = commands::run(&admin, &Fixed, "choose", &cmd(json!({}))).await.unwrap();
    assert!(serde_json::to_value(&a).unwrap()["errors"]["ttn"].is_string(), "no playlist said");
    for name in ["clearChoice", "rank", "compare"] {
        let a = commands::run(&admin, &Fixed, name, &cmd(json!({}))).await.unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), refresh, "{name}");
    }
    assert_eq!(commands::run(&viewer, &Fixed, "rank", &cmd(json!({}))).await.unwrap_err().status, 403, "a viewer ranked");
    let none = commands::run(&admin, &Fixed, "nothing", &cmd(json!({}))).await.unwrap_err();
    assert_eq!((none.status, none.code.as_str()), (404, "WM4001"));
    let no_item = witty::module::CommandRequest { item: None, ..cmd(json!({})) };
    assert_eq!(commands::run(&admin, &Fixed, "rank", &no_item).await.unwrap_err().status, 400);
    // No such playlist, or none said.
    assert_eq!(routes::do_choose(&admin, &Fixed, "7", ChooseBody { ttn: Some(9) }).await.unwrap_err().status, 400);
    assert_eq!(routes::do_choose(&admin, &Fixed, "7", ChooseBody { ttn: None }).await.unwrap_err().status, 400);
    // A DVD is another module's.
    assert_eq!(routes::do_analysis(&viewer, &Fixed, "8").await.unwrap_err().status, 404);
    // When the engine can't read the disc the choice is kept, and the answer says why it can't be more.
    assert_eq!(routes::do_choose(&admin, &Absent, "7", ChooseBody { ttn: Some(4) }).await.unwrap_err().status, 422);
    let kept = store::choice(&admin, "7").await.unwrap().unwrap();
    assert_eq!((kept.ttn, kept.by.as_str()), (4, "1"));
}

// BLU-004, SET-145: "Compare with libbluray" asks only when the setting is on; off, the answer says so and
// libbluray isn't asked.
#[tokio::test]
async fn a_second_opinion_is_asked_only_when_the_setting_is_on() {
    let admin = Fake::as_person("1", true);
    let off = Asked::new(false, not_reached());
    let a = routes::do_rank(&admin, &off, "7", RankBody { second_opinion: true }).await.unwrap().0;
    let so = a.rank.unwrap().second_opinion.unwrap();
    assert_eq!((so.source.as_str(), so.agrees, so.main, so.note.as_str()), ("", false, None, OFF));
    assert_eq!(*off.ranked.lock().unwrap(), [false], "ranked again without asking");
    let state = a.second_opinion.unwrap();
    assert!(!state.enabled && !state.available && state.reason == OFF, "{state:?}");
    assert_eq!(*off.looked.lock().unwrap(), 0, "the setting is off: libbluray isn't looked for");
    // On: the ranking asks, and what libbluray said is the ranking's second opinion.
    let found = SecondState { available: true, version: "1.3.4".into(), ..Default::default() };
    let on = Asked::new(true, found);
    let a = routes::do_rank(&admin, &on, "7", RankBody { second_opinion: true }).await.unwrap().0;
    assert_eq!(*on.ranked.lock().unwrap(), [true]);
    assert_eq!(a.rank.unwrap().second_opinion, Some(agreeing()));
    let state = a.second_opinion.unwrap();
    assert!(state.enabled && state.available && state.version == "1.3.4", "{state:?}");
    // "Rank again" alone never asks.
    let a = routes::do_rank(&admin, &on, "7", RankBody::default()).await.unwrap().0;
    assert!(a.rank.unwrap().second_opinion.is_none());
    assert_eq!(*on.ranked.lock().unwrap(), [true, false]);
    // Asked for in JSON, as the route's body.
    let b: RankBody = serde_json::from_str(r#"{"secondOpinion": true}"#).unwrap();
    assert!(b.second_opinion);
    assert!(!serde_json::from_str::<RankBody>("{}").unwrap().second_opinion);
}

// BLU-008, DVD-007, DSC-023: GET /libbluray says whether a libbluray can be asked, for the settings: asked
// fresh, whether the setting is on or not. Administrators only.
#[tokio::test]
async fn the_libbluray_status_is_for_administrators() {
    let found = SecondState { available: true, version: "1.3.4".into(), ..Default::default() };
    let e = Asked::new(false, found);
    let st = routes::do_libbluray(&Fake::as_person("1", true), &e).await.unwrap().0;
    assert!(!st.enabled && st.available && st.version == "1.3.4" && st.reason.is_empty(), "{st:?}");
    let v = serde_json::to_value(&st).unwrap();
    assert_eq!(v, json!({"enabled": false, "available": true, "version": "1.3.4"}));
    let e = Asked::new(true, SecondState { reason: UNREACHED.into(), ..Default::default() });
    let st = routes::do_libbluray(&Fake::as_person("1", true), &e).await.unwrap().0;
    assert!(st.enabled && !st.available && st.reason == UNREACHED, "{st:?}");
    assert_eq!(routes::do_libbluray(&Fake::as_person("2", false), &e).await.unwrap_err().status, 403);
    assert_eq!(routes::do_libbluray(&Fake::default(), &e).await.unwrap_err().status, 401);
}

// The link between the main process and the libbluray process: one small JSON message each way.
#[test]
fn the_libbluray_link_speaks_small_json() {
    assert_eq!(serde_json::to_value(Ask::Capability).unwrap(), json!({"t": "capability"}));
    assert_eq!(serde_json::to_value(Ask::Read { dir: "a-1".into() }).unwrap(), json!({"t": "read", "dir": "a-1"}));
    let cap = Said::Cap(witty_bluray::libbluray::Cap { available: true, version: "1.3.4".into(), reason: String::new() });
    assert_eq!(serde_json::to_value(&cap).unwrap(), json!({"t": "cap", "available": true, "version": "1.3.4"}));
    let no = Said::failed(UNREACHED);
    assert_eq!(serde_json::to_value(&no).unwrap(), json!({"t": "failed", "why": UNREACHED}));
    let info = witty_bluray::libbluray::Info {
        version: "1.3.4".into(),
        main: Some(1),
        titles: vec![witty_bluray::libbluray::TitleInfo {
            playlist: 1,
            duration: 60.0,
            chapters: 2,
            angles: 1,
            chapter_starts: vec![0.0, 30.0],
            ..Default::default()
        }],
    };
    let said: Said = serde_json::from_str(&link::fit(Said::Info(info.clone()))).unwrap();
    assert_eq!(said, Said::Info(info.clone()));
    // Too large for one message: the chapters' times go first, then it is a failure, said.
    let mut big = info;
    big.titles = (0..10_000)
        .map(|n| witty_bluray::libbluray::TitleInfo { playlist: n, chapter_starts: vec![1.5; 8], ..Default::default() })
        .collect();
    let t = link::fit(Said::Info(big));
    assert!(t.len() <= 1 << 20);
    match serde_json::from_str::<Said>(&t).unwrap() {
        Said::Info(i) => assert!(i.titles.iter().all(|t| t.chapter_starts.is_empty())),
        other => panic!("{other:?}"),
    }
    // A session's folder is one the main process names: a disc can't name a path.
    for bad in ["", "..", "a/b", "a\\b", "x".repeat(65).as_str()] {
        assert!(!link::valid_name(bad), "{bad}");
    }
    assert!(link::valid_name("18f2a9c-3"));
}

#[tokio::test]
async fn bodies_are_limited() {
    let big = vec![b' '; 10].into_iter().chain(b"{}".iter().copied()).collect::<Vec<u8>>();
    let r = routes::read_json::<RankBody>(axum::body::Body::from(big.clone()), 8, "x").await;
    assert_eq!(r.unwrap_err().status, 413);
    assert!(routes::read_json::<RankBody>(axum::body::Body::from(big), 64, "x").await.unwrap().is_some());
    assert!(routes::read_json::<RankBody>(axum::body::Body::empty(), 8, "x").await.unwrap().is_none());
    assert_eq!(routes::read_json::<ChooseBody>(axum::body::Body::from("nope"), 64, "x").await.unwrap_err().status, 400);
    assert!(!store::valid_id("a/b") && !store::valid_id("") && store::valid_id("7"));
}

/// Java, as the administrator's page asks of it.
struct FakeJava(Result<String, String>);

impl engine_glue::JavaCheck for FakeJava {
    async fn check(&self) -> Result<String, String> {
        self.0.clone()
    }
}

#[tokio::test]
async fn bdj_status_is_for_administrators() {
    let found = FakeJava(Ok("17.0.2".into()));
    assert_eq!(routes::do_bdj_status(&Fake::as_person("2", false), &found, true).await.unwrap_err().status, 403);
    assert_eq!(routes::do_bdj_status(&Fake::default(), &found, true).await.unwrap_err().status, 401);
    // What this computer does by itself is told as well, where that is off.
    let plain = |st: &routes::BdjStatus| {
        let mut v = serde_json::to_value(st).unwrap();
        let said = v.as_object_mut().unwrap().remove("offHere").is_some();
        assert_eq!(said, !witty_bluray::bdj::here().on);
        v
    };
    let st = routes::do_bdj_status(&Fake::as_person("1", true), &found, true).await.unwrap().0;
    assert_eq!(plain(&st), json!({"enabled": true, "version": "17.0.2"}));
    let missing = FakeJava(Err("no Java found".into()));
    let st = routes::do_bdj_status(&Fake::as_person("1", true), &missing, true).await.unwrap().0;
    assert_eq!(plain(&st), json!({"enabled": true, "version": "", "error": "no Java found"}));
    // While Java menus are off nothing is tried.
    let st = routes::do_bdj_status(&Fake::as_person("1", true), &found, false).await.unwrap().0;
    assert_eq!(plain(&st), json!({"enabled": false, "version": ""}));
}

/// What is wrong with Java is said without where things are on the server's disk.
#[test]
fn the_java_status_names_no_place_on_the_disk() {
    let why = "this Java cannot run BD-J (1): /srv/m/java/bin/java read /srv/m/java/lib/x and /srv/data/bdj/wittybluray-bdj.jar";
    let said = engine_glue::without_places(why, "/srv/m/java/bin/java", "/srv/data");
    assert_eq!(said, "this Java cannot run BD-J (1): Java read Java's folder/lib/x and the data folder/bdj/wittybluray-bdj.jar");
    assert_eq!(engine_glue::without_places("no Java found", "", ""), "no Java found");
}

#[tokio::test]
async fn sources_answer_for_blurays_the_person_may_see() {
    let ask = |item: &str| SourceRequest { params: BTreeMap::from([("item".into(), json!(item))]), ..Default::default() };
    let viewer = Fake::as_person("2", false);
    let rows = sources::answer(&viewer, &Fixed, "wittybluray.why", &ask("7")).await.unwrap();
    assert!(rows.items.len() >= 3, "{rows:?}");
    for nothing in [
        sources::answer(&Fake::as_person("3", false), &Fixed, "wittybluray.why", &ask("7")).await.unwrap(),
        sources::answer(&viewer, &Fixed, "wittybluray.why", &ask("8")).await.unwrap(),
        sources::answer(&viewer, &Fixed, "wittybluray.why", &ask("no/such")).await.unwrap(),
        sources::answer(&viewer, &Fixed, "wittybluray.why", &SourceRequest::default()).await.unwrap(),
        sources::answer(&Fake::default(), &Fixed, "wittybluray.why", &ask("7")).await.unwrap(),
    ] {
        assert!(nothing.items.is_empty());
    }
    assert_eq!(sources::answer(&viewer, &Absent, "wittybluray.why", &ask("7")).await.unwrap_err().status, 422);
}

// TestDual: what the module keeps goes with it only when its data is not kept.
#[tokio::test]
async fn data_goes_with_the_module_only_when_not_kept() {
    let s = Fake::as_person("1", true);
    store::set_labels(&s, "7", &names(&[("1", "a")], &[])).await.unwrap();
    store::set_choice(&s, "7", &Choice { ttn: 2, by: "1".into(), ..Default::default() }).await.unwrap();
    let kept = |engine: &str| store::Kept {
        engine: engine.into(),
        disc: "d".into(),
        label: "L".into(),
        runtime_sec: 1.0,
        rank: Rank { engine: engine.into(), main: Some(2), ..Default::default() },
    };
    store::keep(&s, "7", &kept("e1")).await.unwrap();
    store::set_labels(&s, "9", &names(&[("1", "b")], &[])).await.unwrap();
    s.store.lock().unwrap().insert("other/x".into(), json!(1));
    // A ranking is believed for its engine and its disc only.
    assert!(store::kept(&s, "7", "e1", "d").await.unwrap().is_some());
    assert!(store::kept(&s, "7", "e2", "d").await.unwrap().is_none(), "another engine's ranking was believed");
    assert!(store::kept(&s, "7", "e1", "other").await.unwrap().is_none(), "another disc's ranking was believed");
    store::forget_item(&s, "7").await.unwrap();
    assert_eq!(s.store.lock().unwrap().len(), 2, "an item that went took its names, choice and ranking");
    store::keep(&s, "9", &kept("e1")).await.unwrap();
    store::forget_all(&s).await.unwrap();
    assert_eq!(s.store.lock().unwrap().keys().collect::<Vec<_>>(), ["other/x"], "uninstalling removes the module's own");
}

// TestKeyFollowsTheDisc
#[test]
fn key_follows_the_disc() {
    // An item's files are told apart by what they are, and the item by when the host says it changed.
    let k = disckey::of_item("7", &[(0, "a.iso", 10)], "t", "v1");
    assert_eq!(k, disckey::of_item("7", &[(0, "a.iso", 10)], "t", "v1"), "the same disc has two keys");
    assert_ne!(k, disckey::of_item("7", &[(0, "a.iso", 11)], "t", "v1"), "a disc that changed size kept its key");
    assert_ne!(k, disckey::of_item("7", &[(0, "a.iso", 10)], "t", "v2"), "another module version shares the key");
    assert_ne!(k, disckey::of_item("7", &[(0, "a.iso", 10)], "u", "v1"), "a disc that changed kept its key");
    assert_ne!(k, disckey::of_item("8", &[(0, "a.iso", 10)], "t", "v1"));
    let mut item = Item { id: "7".into(), ..Default::default() };
    item.files.push(ItemFile {
        index: 0,
        name: "BDMV/index.bdmv".into(),
        size: 4,
        mime: None,
        path: "BDMV/index.bdmv".into(),
        modified: None,
        folder: Default::default(),
    });
    let a = engine_glue::key(&item);
    item.files[0].size = 5;
    assert_ne!(engine_glue::key(&item), a);
    assert_eq!(engine_glue::digest(&a), engine_glue::digest(&a));
    assert_ne!(engine_glue::digest(&a), engine_glue::digest(&engine_glue::key(&item)));
}

// TestCacheIsBounded
#[test]
fn cache_is_bounded() {
    let c = Cache::new(3);
    for i in 0..10 {
        c.put(&i.to_string(), i);
    }
    assert_eq!(c.len(), 3);
    assert!(c.get("6").is_none(), "the oldest wasn't forgotten");
    assert_eq!(c.get("9"), Some(9));
    c.put("9", 90);
    assert_eq!((c.get("9"), c.len()), (Some(90), 3), "putting again didn't replace");
    c.forget("9");
    assert_eq!(c.len(), 2);
    c.clear();
    assert!(c.is_empty());
}

/// A file made of bytes in memory, which counts what is asked of it.
struct Mem(Vec<u8>, Arc<Mutex<Vec<(u64, usize)>>>);

impl Fetch for Mem {
    fn fetch(&self, offset: u64, length: usize) -> io::Result<Vec<u8>> {
        self.1.lock().unwrap().push((offset, length));
        let from = (offset as usize).min(self.0.len());
        Ok(self.0[from..(from + length).min(self.0.len())].to_vec())
    }
}

#[test]
fn the_reader_reads_by_range() {
    let data: Vec<u8> = (0..=255u8).cycle().take(3_000_000).collect();
    let asked = Arc::new(Mutex::new(vec![]));
    let r = Reader::new(Mem(data.clone(), asked.clone()), data.len() as u64);
    let mut buf = vec![0u8; 2_500_000];
    assert_eq!(r.read_at(&mut buf, 1000).unwrap(), 2_500_000);
    assert_eq!(buf[..], data[1000..2_501_000]);
    assert!(asked.lock().unwrap().iter().all(|&(_, l)| l <= crate::reader::MAX_PIECE), "a request asked for too much");
    // Past the end gives what is left, then nothing.
    let mut tail = [0u8; 64];
    assert_eq!(r.read_at(&mut tail, 2_999_990).unwrap(), 10);
    assert_eq!(r.read_at(&mut tail, 3_000_000).unwrap(), 0);
    assert!(r.read_at(&mut tail, -1).is_err());
}

#[test]
fn an_items_files_are_a_disc() {
    let file = |index, name: &str, size| ItemFile {
        index,
        name: name.into(),
        size,
        mime: None,
        path: name.into(),
        modified: None,
        folder: Default::default(),
    };
    let item = |files| Item { id: "7".into(), title: "Film".into(), files, ..Default::default() };
    let make = |_: i64, size: u64| -> Arc<dyn Image> { Arc::new(Reader::new(Mem(vec![7; size as usize], Arc::default()), size)) };
    // A folder: the item's own folder name is taken off, and files are found ignoring case.
    let d = open_with(&item(vec![file(0, "Film/BDMV/index.bdmv", 4), file(1, "Film/BDMV/STREAM/00001.m2ts", 8)]), make).unwrap();
    assert_eq!(d.label(), "Film");
    assert!(d.find("bdmv/INDEX.bdmv").is_some() && !d.is_image());
    assert_eq!(d.read_file("BDMV/index.bdmv", 100).unwrap(), vec![7; 4]);
    assert!(d.read_file("BDMV/STREAM/00001.m2ts", 4).is_err(), "a file over the limit was read");
    assert!(open_with(&item(vec![]), make).is_err());
}

// ---------------------------------------------------------------------------------------------
// The settings
// ---------------------------------------------------------------------------------------------

fn vals(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
}

#[test]
fn settings_are_read_in_range() {
    let none = BTreeMap::new();
    assert_eq!(Prefs::from_values(&none, &none), Prefs::default());
    let p = Prefs::from_values(
        &vals(&[("region", json!("B")), ("age", json!(300)), ("country", json!("de")), ("bdj", json!("on")), ("lowPower", json!(true))]),
        &vals(&[("menuLanguage", json!("")), ("audioLanguage", json!(" fr ")), ("subtitleLanguage", json!("ger"))]),
    );
    assert_eq!((p.region, p.age, p.country.as_str()), (2, 0, "DE"));
    assert_eq!((p.menu_language.as_str(), p.audio_language.as_str(), p.subtitle_language.as_str()), ("", "fr", "ger"));
    // No setting turns Java on where it can't run.
    assert!(p.bdj == witty_bluray::bdj::here().on && p.low_power);
    assert_eq!(Prefs::from_values(&vals(&[("country", json!("Germany"))]), &none).country, "");
    assert_eq!(Prefs::from_values(&vals(&[("age", json!(18))]), &none).age, 18);
    // A person's own choice beats the module's value; without one, the module's is used.
    let p = Prefs::from_values(&vals(&[("audioLanguage", json!("en"))]), &vals(&[("subtitleLanguage", json!("nl"))]));
    assert_eq!((p.audio_language.as_str(), p.subtitle_language.as_str()), ("en", "nl"));
    let long = "x".repeat(40);
    assert_eq!(Prefs::from_values(&vals(&[("menuLanguage", json!(long))]), &none).menu_language.len(), crate::prefs::MAX_LANGUAGE);
}

/// `javaPath` was a setting once. One that is still saved is passed over, whatever it holds, and the rest is read.
#[test]
fn a_saved_java_path_is_ignored() {
    let none = BTreeMap::new();
    for old in [json!("/opt/java"), json!(""), json!(null), json!(7), json!({"a": 1})] {
        let p = Prefs::from_values(&vals(&[("javaPath", old), ("bdj", json!("on")), ("region", json!("B"))]), &none);
        assert_eq!(p, Prefs { bdj: witty_bluray::bdj::here().on, region: 2, ..Default::default() });
    }
}

#[test]
fn regions_are_registers() {
    // A is 1, B is 2, C is 4: what the player's region register holds.
    for (letter, register) in [("A", 1), ("B", 2), ("C", 4), ("b", 2), (" c ", 4), ("", 1), ("Z", 1)] {
        assert_eq!(crate::prefs::region_register(letter), register, "{letter:?}");
    }
    let s = Prefs { region: 4, age: 12, country: "NL".into(), bdj: true, audio_language: "nl".into(), ..Default::default() }.session();
    assert_eq!((s.bluray_region, s.bluray_age, s.country.as_str(), s.bdj, s.wide), (4, 12, "NL", true, true));
    assert_eq!((s.dvd_region, s.dvd_parental), (0, 0), "a Blu-ray's settings are no DVD's");
    assert_eq!(s.audio_language, "nl");
    // Through the host's settings, as the routes get them.
    let host = witty::host::Settings {
        values: vals(&[("region", json!("C"))]),
        person: vals(&[("audioLanguage", json!("de"))]),
        ..Default::default()
    };
    let s = engine_glue::session_prefs(&host);
    assert_eq!((s.bluray_region, s.audio_language.as_str()), (4, "de"));
}

// ---------------------------------------------------------------------------------------------
// What the host's transcode is asked for
// ---------------------------------------------------------------------------------------------

fn media() -> witty_disc_session::Media {
    witty_disc_session::Media {
        kind: "clip".into(),
        token: "p00800-g1".into(),
        container: "mpegts".into(),
        files: vec!["BDMV/STREAM/00005.m2ts".into()],
        extents: vec![[0, 0, 6144], [0, -1, 0]],
        video: 0x1011,
        audio: 0x1100,
        ..Default::default()
    }
}

#[test]
fn chapter_names_and_the_host_requests() {
    let media = media();
    let opts = witty_disc_routes::StreamOptions {
        audio: 0x1100,
        aspect: "16:9".into(),
        low_power: true,
        start: 12.5,
        length: 30.0,
        angle: 2,
        max_height: 360,
        ..Default::default()
    };
    let b = engine_glue::transcode_body("7", &media, &opts);
    assert_eq!(b["maxHeight"].as_i64(), Some(360), "a preview's height goes to the host");
    assert_eq!((b["item"].as_str(), b["profile"].as_str(), b["start"].as_f64()), (Some("7"), Some("video-hls"), Some(12.5)));
    assert_eq!(b["media"]["extents"], json!([[0, 0, 6144], [0, -1, 0]]), "the extents went as they are");
    assert_eq!((b["aspect"].as_str(), b["lowPower"].as_bool(), b["angle"].as_i64()), (Some("16:9"), Some(true), Some(2)));
    assert_eq!(b["length"].as_f64(), Some(30.0), "how long to go on for");
    assert_eq!(b["audio"], "4352");
    assert_eq!(b["output"], json!({"format": "hls", "to": "stream"}));
    // The host's own schema takes it, and nothing it doesn't know is sent.
    let t = engine_glue::typed(b).unwrap();
    assert_eq!(t.item.as_deref(), Some("7"));
    assert_eq!(t.media.as_ref().and_then(|m| m.container.as_deref()), Some("mpegts"));
    assert_eq!(t.media.as_ref().map(|m| m.extents.len()), Some(2));
    // Nothing set: only what is needed.
    let plain = engine_glue::transcode_body("7", &media, &witty_disc_routes::StreamOptions::default());
    assert!(
        plain.get("start").is_none()
            && plain.get("length").is_none()
            && plain.get("audio").is_none()
            && plain.get("lowPower").is_none()
            && plain.get("maxHeight").is_none()
    );
    let st = engine_glue::still_body("7", &media, 30.0, "thumbs/7/p00800-g1-30000.jpg");
    assert_eq!(st["still"], true);
    assert_eq!(st["output"], json!({"format": "jpeg", "to": "data:thumbs/7/p00800-g1-30000.jpg"}));
    assert!(st["maxHeight"].as_i64().unwrap() > 0);
    let t = engine_glue::typed(st).unwrap();
    assert_eq!((t.still, t.start), (Some(true), Some(30.0)));
    // A picture is kept under the item, the playlist's token and the second: asked again, it is the same file.
    assert_eq!(engine_glue::still_name("7", &media, 30.0), "thumbs/7/p00800-g1-30000-v2.jpg");
    assert_ne!(engine_glue::still_name("7", &media, 31.0), engine_glue::still_name("7", &media, 30.0));
    assert!(!engine_glue::still_name("../x", &media, 1.0).contains(".."), "an item's name is no path");
    // A second sound and picture go beside the media, as the host takes them; a chapter's picture has neither.
    let own = witty_disc_session::Media { token: "s0-1b00".into(), video: 0x1b00, ..media.clone() };
    let both = witty_disc_session::Media {
        hdr: true,
        second_audio: Some(witty_disc_session::SecondAudio { audio: 0x1a00, ..Default::default() }),
        second_video: Some(witty_disc_session::SecondVideo {
            media: Some(Box::new(own)),
            video: 0x1b00,
            at: 20.0,
            x: 0.5,
            y: 0.1,
            width: 0.25,
        }),
        ..media.clone()
    };
    let b = engine_glue::transcode_body("7", &both, &opts);
    assert!(b["media"].get("secondAudio").is_none() && b["media"].get("secondVideo").is_none() && b.get("hdr").is_none());
    let t = engine_glue::typed(b).unwrap();
    assert_eq!(t.second_audio.as_ref().map(|a| (a.audio, a.media.is_none())), Some((0x1a00, true)));
    let v = t.second_video.expect("the second picture");
    assert_eq!((v.video, v.at, v.x, v.width), (0x1b00, Some(20.0), 0.5, 0.25));
    assert_eq!(v.media.and_then(|m| m.token).as_deref(), Some("s0-1b00"));
    let asked = witty_disc_routes::StreamOptions { hdr: true, hdr_as: "keep".into(), ..Default::default() };
    assert_eq!(engine_glue::transcode_body("7", &both, &asked)["hdr"], "keep", "the viewer's choice");
    let st = engine_glue::typed(engine_glue::still_body("7", &both, 1.0, "x.jpg")).unwrap();
    assert!(st.second_audio.is_none() && st.second_video.is_none() && st.hdr == Some(witty::host::TranscodeRequestHdr::Normal));
    // The disc's extents may be many: a stream over the host's limit is the host's to refuse, not ours to cut.
    let mut big = media.clone();
    big.extents = vec![[0, 0, 1]; 5000];
    assert_eq!(engine_glue::transcode_body("7", &big, &opts)["media"]["extents"].as_array().unwrap().len(), 5000);
}

// ---------------------------------------------------------------------------------------------
// The rows of the sections (sections.rs)
// ---------------------------------------------------------------------------------------------

fn rows_of(info: &DiscInfo, labels: &Labels, choice: Option<&Choice>, who: Who, source: &str) -> Vec<Value> {
    let req = SourceRequest { params: BTreeMap::from([("item".into(), json!("7"))]), limit: Some(5000), ..Default::default() };
    let mut info = info.clone();
    if let Some(c) = choice {
        info = info.with_main(c.ttn);
    }
    if let Some(p) = info.page.as_mut() {
        labels.apply(p);
    }
    let r = Rows { source, item: "7", info: &info, labels, choice, who, req: &req, disc_query: "" };
    sections::answer(&r).items.into_iter().map(|m| json!(m)).collect()
}

fn an_admin() -> Who {
    Who { id: "1".into(), admin: true }
}

fn a_viewer() -> Who {
    Who { id: "2".into(), admin: false }
}

// TestSources
#[test]
fn sources_rows() {
    let info = Fixed::info(Want { page: true });
    let none = Labels::default();
    let f = rows_of(&info, &none, None, a_viewer(), "wittybluray.feature");
    assert!(f.len() == 2 && f[0]["title"] == "Play the movie" && f[0]["route"] == "/play/disc/wittybluray/7?mode=title", "feature: {f:?}");
    assert_eq!(f[0]["subtitle"], "1 hr 30 min");
    assert_eq!(f[1]["subtitle"], "2 chapters");
    let s = rows_of(&info, &none, None, a_viewer(), "wittybluray.scenes");
    assert!(s.len() == 2 && s[1]["images"]["backdrop"] == "/api/v2/modules/wittybluray/discs/7/thumb/2/2", "scenes: {s:?}");
    assert_eq!(s[0]["title"], "Scene 1");
    assert_eq!(s[1]["route"], "/play/disc/wittybluray/7?mode=title&ttn=2&chapter=2");
    let why = rows_of(&info, &none, None, an_admin(), "wittybluray.why");
    assert!(why.len() >= 3 && why[0]["title"] == "Playlist 00002 is the film", "why: {why:?}");
    let op = |r: &Value| r["action"]["op"].as_str().unwrap_or("").to_owned();
    assert!(why.iter().any(|r| op(r) == "wittybluray:choose" && r["action"]["params"]["ttn"] == 1), "no choose: {why:?}");
    assert!(why.iter().any(|r| op(r) == "wittybluray:rank"), "no rank: {why:?}");
    assert!(why.iter().all(|r| r["action"]["item"].is_null() || r["action"]["item"] == "7"));
    // With the setting off there is no compare action; a row says why.
    assert!(!why.iter().any(|r| op(r) == "wittybluray:compare"), "{why:?}");
    let not = why.iter().find(|r| r["id"] == "compare").expect("a row that says why");
    assert_eq!((not["title"].as_str(), not["subtitle"].as_str()), (Some("No comparison with libbluray"), Some(OFF)));
    for r in rows_of(&info, &none, None, a_viewer(), "wittybluray.why") {
        assert!(r["action"].is_null(), "a viewer's row runs {}", op(&r));
    }
    assert!(rows_of(&info, &none, None, a_viewer(), "wittybluray.refusal").is_empty(), "a refusal of a disc that plays");
    // The bonus feature and the menu, with the names given.
    let names = names(&[("1", "Making of")], &[("2", "2", "The dragon")]);
    let b = rows_of(&info, &names, None, a_viewer(), "wittybluray.bonus");
    assert!(b.len() == 1 && b[0]["title"] == "Making of" && b[0]["subtitle"] == "5 min · playlist 1", "{b:?}");
    assert_eq!(rows_of(&info, &names, None, a_viewer(), "wittybluray.scenes")[1]["title"], "The dragon");
    let m = rows_of(&info, &none, None, a_viewer(), "wittybluray.menus");
    assert!(m.len() == 1 && m[0]["route"] == "/play/disc/wittybluray/7?mode=menu&menu=title" && m[0]["title"] == "Top menu", "{m:?}");
    // A chosen playlist is the film: the engine's pick is another candidate in Why, and the admin may clear.
    let c = Choice { ttn: 1, by: "1".into(), ..Default::default() };
    let why = rows_of(&info, &none, Some(&c), an_admin(), "wittybluray.why");
    assert_eq!(why[0]["title"], "Playlist 00001 was chosen as the film");
    assert!(why.iter().any(|r| op(r) == "wittybluray:clearChoice"), "{why:?}");
    // Paging.
    let req = SourceRequest { limit: Some(1), ..Default::default() };
    let r =
        Rows { source: "wittybluray.why", item: "7", info: &info, labels: &none, choice: None, who: an_admin(), req: &req, disc_query: "" };
    let a = sections::answer(&r);
    assert!(a.items.len() == 1 && a.next.as_deref() == Some("1") && a.total.is_some_and(|t| t >= 3));
}

// BLU-015, BLU-072: "Compare with libbluray" is offered to administrators only when the setting is on, the disc
// isn't encrypted and a libbluray can be asked; otherwise a row says why not, in words.
#[test]
fn the_compare_row_is_there_when_a_libbluray_can_be_asked() {
    let mut info = Fixed::info(Want { page: true });
    info.second = SecondState { enabled: true, available: true, version: "1.3".into(), reason: String::new() };
    let why = rows_of(&info, &Labels::default(), None, an_admin(), "wittybluray.why");
    let compare = why.iter().find(|r| r["id"] == "compare").expect("a compare row");
    assert_eq!(compare["title"], "Compare with libbluray");
    assert_eq!(compare["subtitle"], "libbluray 1.3 · on this server");
    assert_eq!(compare["action"]["op"], "wittybluray:compare");
    let viewer = rows_of(&info, &Labels::default(), None, a_viewer(), "wittybluray.why");
    assert!(!viewer.iter().any(|r| r["id"] == "compare"));
    let why_not = |info: &DiscInfo| {
        let why = rows_of(info, &Labels::default(), None, an_admin(), "wittybluray.why");
        let r = why.iter().find(|r| r["id"] == "compare").expect("a compare row").clone();
        assert!(r["action"].is_null() && r["title"] == "No comparison with libbluray", "{r}");
        r["subtitle"].as_str().unwrap().to_owned()
    };
    info.second = SecondState { enabled: true, available: false, version: String::new(), reason: UNREACHED.into() };
    assert_eq!(why_not(&info), UNREACHED);
    info.second = SecondState { enabled: false, available: true, version: "1.3".into(), reason: String::new() };
    assert_eq!(why_not(&info), OFF);
    info.second = SecondState { enabled: true, available: true, version: "1.3".into(), reason: String::new() };
    info.scrambled = true;
    assert_eq!(why_not(&info), ENCRYPTED);
}

#[test]
fn the_copy_says_what_was_mended_and_what_a_second_opinion_said() {
    let mut info = Fixed::info(Want { page: true });
    let rk = info.rank.as_mut().unwrap();
    rk.repairs = vec!["index.bdmv was read from the disc's backup copy".into()];
    rk.repair_count = 3;
    rk.issues = vec![
        Issue { severity: "error".into(), kind: "missing".into(), ttn: Some(7), what: "The playlist names a clip that isn't there".into() },
        Issue { severity: "warn".into(), kind: "length".into(), ttn: None, what: "A clip is shorter than its information says".into() },
    ];
    rk.padded_sectors = 4;
    rk.second_opinion = Some(SecondOpinion { main: None, note: UNREACHED.into(), ..Default::default() });
    let none = Labels::default();
    let copy = rows_of(&info, &none, None, a_viewer(), "wittybluray.copy");
    let id = |i: usize| copy[i]["id"].as_str().unwrap().to_owned();
    assert_eq!((id(0).as_str(), id(1).as_str(), id(2).as_str(), id(3).as_str()), ("repair-0", "repairs-more", "issue-0", "issue-1"));
    assert_eq!(copy[1]["title"], "2 more mended");
    assert_eq!(copy[2]["title"], "The playlist names a clip that isn't there · playlist 7");
    assert_eq!(copy[2]["badges"][0], "Won't play");
    assert_eq!(copy[3]["title"], "A clip is shorter than its information says");
    assert_eq!(copy[3]["badges"][0], "Note");
    assert_eq!(copy[4]["title"], "4 unreadable sectors were read as blank");
    assert_eq!(copy[5]["title"], "No second opinion");
    assert_eq!(copy[5]["subtitle"], UNREACHED);
    assert!(copy.iter().all(|r| r["id"] != "diagnose"), "a viewer isn't offered the diagnosis");
    assert_eq!(rows_of(&info, &none, None, an_admin(), "wittybluray.copy").last().unwrap()["route"], "/settings/diagnoser?item=7");
    // Another reader that read the disc.
    info.rank.as_mut().unwrap().second_opinion = Some(SecondOpinion {
        source: "libbluray 1.3".into(),
        agrees: false,
        main: Some(3),
        differences: vec!["a".into(), "b".into()],
        ..Default::default()
    });
    let copy = rows_of(&info, &none, None, a_viewer(), "wittybluray.copy");
    let so = copy.iter().find(|r| r["id"] == "second-opinion").unwrap();
    assert_eq!((so["title"].as_str(), so["subtitle"].as_str()), (Some("libbluray 1.3 reads it differently"), Some("a; b")));
    info.rank.as_mut().unwrap().second_opinion =
        Some(SecondOpinion { source: "libbluray 1.3".into(), agrees: true, main: Some(2), ..Default::default() });
    let so = rows_of(&info, &none, None, a_viewer(), "wittybluray.copy").into_iter().find(|r| r["id"] == "second-opinion").unwrap();
    assert_eq!((so["title"].as_str(), so["badges"][0].as_str()), (Some("libbluray 1.3 agrees"), Some("Agrees")));
}

#[test]
fn an_encrypted_disc_gets_a_plain_refusal() {
    let mut info = Fixed::info(Want { page: true });
    info.scrambled = true;
    info.label = "FILM_DISC".into();
    info.page = None;
    let none = Labels::default();
    let r = rows_of(&info, &none, None, a_viewer(), "wittybluray.refusal");
    assert_eq!(r.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["refused", "disc", "film"]);
    assert_eq!(r[0]["badges"][0], "Encrypted");
    assert_eq!(r[1]["title"], "Disc · FILM_DISC");
    assert_eq!(r[2]["title"], "Playlist 00002 looks like the film · 1 hr 30 min");
    for s in [
        "wittybluray.feature",
        "wittybluray.scenes",
        "wittybluray.bonus",
        "wittybluray.menus",
        "wittybluray.episodes",
        "wittybluray.versions",
    ] {
        assert!(rows_of(&info, &none, None, an_admin(), s).is_empty(), "{s} of a disc that can't play");
    }
    // Nothing to choose among an encrypted disc's playlists, and nothing to play.
    for r in rows_of(&info, &none, None, an_admin(), "wittybluray.why") {
        assert!(r["route"].is_null(), "{r}");
        assert!(r["action"]["op"] != "wittybluray:choose", "{r}");
    }
}

// ---------------------------------------------------------------------------------------------
// The engine on discs it really reads
// ---------------------------------------------------------------------------------------------

/// A synthetic disc on disk, as the engine reads it through the module's `DiscFs`.
fn read(d: &synth::SynDisc) -> (DiscInfo, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    d.write_folder_at(dir.path());
    let fs = witty_disc_fs::open_path(dir.path()).unwrap();
    (engine_glue::analyze(fs, "Film", None).unwrap(), dir)
}

#[test]
fn a_real_disc_is_a_page_and_a_ranking() {
    let (disc, film) = synth::small_disc(5);
    assert!(!film.is_empty());
    let (info, _d) = read(&disc);
    let rank = info.rank.as_ref().unwrap();
    assert_eq!((info.kind.as_str(), info.engine_main, rank.main), ("bluray", Some(800), Some(800)));
    assert!(!info.scrambled && rank.confidence > 0.0 && !rank.level.is_empty() && !rank.why.is_empty());
    assert_eq!(rank.engine, engine_glue::ENGINE);
    assert!(rank.decoys >= 12 && rank.candidates.len() <= engine_glue::RANK_CANDIDATES);
    assert!(rank.candidates.iter().all(|c| c.class != "decoy" && c.class != "menu"));
    assert!(rank.candidates.iter().any(|c| c.ttn == 800 && c.class == "main"));
    assert!(info.runtime_sec > 3000.0, "the film plays {} seconds", info.runtime_sec);
    let page = info.page.as_ref().unwrap();
    let main = page.main.as_ref().unwrap();
    assert_eq!(main.ttn, 800);
    assert!(main.chapters.len() >= 2 && main.angles >= 1 && main.wide);
    assert!(page.hidden.is_some_and(|h| h >= 12), "the decoys aren't counted as hidden: {:?}", page.hidden);
    assert!(page.extras.iter().all(|t| t.ttn != 800 && t.duration_sec >= 10.0));
    assert!(page.extras.windows(2).all(|w| w[0].duration_sec >= w[1].duration_sec), "the others aren't longest first");
    assert!(page.extras.len() < 20, "decoys are listed as extras");
    // An administrator's choice takes the film's place.
    let kit = info.kit.clone().unwrap();
    assert!(kit.chooseable.contains(&800));
    let other = *kit.chooseable.iter().find(|n| **n != 800).expect("another playlist to choose");
    let chosen = info.clone().with_main(other).page.unwrap();
    assert_eq!(chosen.main.as_ref().unwrap().ttn, other);
    assert!(chosen.extras.iter().all(|t| t.ttn != other));
    // A playlist the disc doesn't have leaves the engine's pick the film.
    assert_eq!(info.clone().with_main(99_999).page.unwrap().main.unwrap().ttn, 800);
    // Every section answers on a real disc, and a viewer's rows hold no command.
    let none = Labels::default();
    for n in sources::NAMES {
        for who in [an_admin(), a_viewer()] {
            let _ = rows_of(&info, &none, None, who, n);
        }
    }
    assert_eq!(rows_of(&info, &none, None, a_viewer(), "wittybluray.feature").len(), if main.chapters.len() > 1 { 2 } else { 1 });
    assert_eq!(rows_of(&info, &none, None, a_viewer(), "wittybluray.scenes").len(), main.chapters.len());
    // The ranking goes to the store and comes back as it was.
    let again: Rank = serde_json::from_value(serde_json::to_value(rank).unwrap()).unwrap();
    assert_eq!(&again, rank);
}

// BIM-219, BLU-004: a libbluray's reading of a real disc is weighed in its ranking and kept with it, and the
// page's rows say what it said; when it couldn't be asked, they say why.
#[test]
fn a_libblurays_second_opinion_reaches_the_ranking_and_the_rows() {
    let (disc, _) = synth::small_disc(5);
    let dir = tempfile::tempdir().unwrap();
    disc.write_folder_at(dir.path());
    let open = || witty_disc_fs::open_path(dir.path()).unwrap();
    let alone = engine_glue::analyze(open(), "Film", None).unwrap();
    let alone_rank = alone.rank.clone().unwrap();
    assert!(alone_rank.second_opinion.is_none());
    // A fake libbluray that picks the same film, as the libbluray process would answer.
    let agrees = |d: &witty_bluray::Disc| -> Result<witty_bluray::heuristics::SecondOpinion, String> {
        let main = d.analyze(&witty_bluray::RankOptions::default()).main;
        Ok(witty_bluray::heuristics::SecondOpinion { source: "libbluray 1.3.4".into(), main, titles: vec![] })
    };
    let asked = engine_glue::analyze(open(), "Film", Some(&agrees as &engine_glue::Asker)).unwrap();
    let rank = asked.rank.clone().unwrap();
    let so = rank.second_opinion.clone().unwrap();
    assert!(so.agrees && so.source == "libbluray 1.3.4" && so.main == Some(800) && so.note.is_empty(), "{so:?}");
    assert_eq!(rank.main, alone_rank.main);
    assert!(rank.confidence >= alone_rank.confidence, "agreement lowered the confidence");
    let copy = rows_of(&asked, &Labels::default(), None, a_viewer(), "wittybluray.copy");
    let row = copy.iter().find(|r| r["id"] == "second-opinion").unwrap();
    assert_eq!((row["title"].as_str(), row["badges"][0].as_str()), (Some("libbluray 1.3.4 agrees"), Some("Agrees")));
    // One that picks another playlist: the differences are said.
    let differs = |_: &witty_bluray::Disc| -> Result<witty_bluray::heuristics::SecondOpinion, String> {
        Ok(witty_bluray::heuristics::SecondOpinion { source: "libbluray 1.3.4".into(), main: Some(1), titles: vec![] })
    };
    let asked = engine_glue::analyze(open(), "Film", Some(&differs as &engine_glue::Asker)).unwrap();
    let so = asked.rank.clone().unwrap().second_opinion.unwrap();
    assert!(!so.agrees && so.main == Some(1) && so.differences.iter().any(|d| d.starts_with("disc main: WittyBluray 00800")), "{so:?}");
    let copy = rows_of(&asked, &Labels::default(), None, a_viewer(), "wittybluray.copy");
    let row = copy.iter().find(|r| r["id"] == "second-opinion").unwrap();
    assert_eq!(row["title"], "libbluray 1.3.4 reads it differently");
    // One that couldn't be asked: the ranking is WittyBluray's own, and says why.
    let missing = |_: &witty_bluray::Disc| -> Result<witty_bluray::heuristics::SecondOpinion, String> { Err(UNREACHED.into()) };
    let asked = engine_glue::analyze(open(), "Film", Some(&missing as &engine_glue::Asker)).unwrap();
    let rank = asked.rank.unwrap();
    assert_eq!(rank.main, alone_rank.main);
    assert_eq!(rank.second_opinion.map(|s| (s.main, s.note)), Some((None, UNREACHED.to_owned())));
}

#[test]
fn an_encrypted_real_disc_is_ranked_but_has_no_page() {
    let (disc, _) = synth::small_disc(5);
    let dir = tempfile::tempdir().unwrap();
    disc.write_folder_at(dir.path());
    // An AACS folder and no stream that could be looked at: nothing can be told to be readable.
    std::fs::remove_dir_all(dir.path().join("BDMV/STREAM")).unwrap();
    std::fs::create_dir_all(dir.path().join("AACS")).unwrap();
    std::fs::write(dir.path().join("AACS/Unit_Key_RO.inf"), [0u8; 64]).unwrap();
    // BLU-050: libbluray is never asked about it, and the ranking says why.
    let never = |_: &witty_bluray::Disc| -> Result<witty_bluray::heuristics::SecondOpinion, String> {
        panic!("libbluray was asked about an encrypted disc")
    };
    let info = engine_glue::analyze(witty_disc_fs::open_path(dir.path()).unwrap(), "Film", Some(&never as &engine_glue::Asker)).unwrap();
    assert!(info.scrambled && info.page.is_none() && info.kit.is_none());
    let rank = info.rank.unwrap();
    assert!(rank.protected, "the ranking doesn't say the disc is encrypted");
    assert_eq!(rank.second_opinion.map(|s| s.note).as_deref(), Some(ENCRYPTED), "nothing but our own reader looks at an encrypted disc");
}

#[tokio::test]
async fn what_the_engine_says_is_ranked_once_and_kept() {
    // A kept ranking is what a disc is told from, until the engine or the disc changes.
    let (disc, _) = synth::small_disc(5);
    let (info, _d) = read(&disc);
    let item = Item { id: "7".into(), kind: "bluray-iso".into(), ..Default::default() };
    let s = Fake::as_person("1", true);
    let k = store::Kept {
        engine: engine_glue::ENGINE.into(),
        disc: engine_glue::digest(&engine_glue::key(&item)),
        label: info.label.clone(),
        runtime_sec: info.runtime_sec,
        rank: info.rank.clone().unwrap(),
    };
    store::keep(&s, "7", &k).await.unwrap();
    let got = store::kept(&s, "7", engine_glue::ENGINE, &k.disc).await.unwrap().unwrap();
    assert_eq!(got, k);
    // A kept ranking is a disc's analysis without a page.
    let again = engine_glue::from_kept(got);
    assert_eq!((again.engine_main, again.kind.as_str(), again.page.is_none()), (info.engine_main, "bluray", true));
    assert_eq!(again.runtime_sec, info.runtime_sec);
    assert_eq!(again.rank, info.rank);
}

#[test]
fn the_opener_opens_a_real_disc_with_and_without_java() {
    let (disc, _) = synth::small_disc(5);
    let dir = tempfile::tempdir().unwrap();
    disc.write_folder_at(dir.path());
    let open = |bdj: bool| {
        let fs = witty_disc_fs::open_path(dir.path()).unwrap();
        let prefs = Prefs { bdj, ..Default::default() }.session();
        (engine_glue::session_opener())(fs, false, prefs)
    };
    // Without Java, and with it asked for but no data folder to run it in: the disc plays from its playlists.
    let s = open(false).unwrap_or_else(|e| panic!("{e}"));
    assert!(!s.info().titles.is_empty());
    assert!(open(true).is_ok());
}

// ---------------------------------------------------------------- the disc check

mod disc_check {
    use super::*;
    use crate::check::{CheckAnswer, CheckBody, Checks, check_fs, do_check, do_library_check};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use witty_bluray::diagnose::{DiscOptions, Finding, Severity};
    use witty_disc_check::{Line, MAX_WAITING, NoRest};

    /// Checks that answer from a list, the way the host's items would.
    struct Fixed(Vec<Result<CheckAnswer, Problem>>);

    impl Checks for Fixed {
        async fn check(&self, item: &Item, _: DiscOptions, _: bool, run: Option<String>) -> Result<CheckAnswer, Problem> {
            assert!(run.is_none());
            let n: usize = item.id.parse().unwrap_or(0) % self.0.len();
            self.0[n].clone()
        }
        async fn discs(&self) -> Result<Vec<Item>, Problem> {
            Ok((0..self.0.len()).map(|i| Item { id: i.to_string(), title: format!("Disc {i}"), ..Default::default() }).collect())
        }
    }

    fn answer(f: Vec<Finding>) -> Result<CheckAnswer, Problem> {
        Ok(CheckAnswer { ok: crate::check::is_ok(&f), scrambled: false, label: String::new(), findings: f })
    }

    #[tokio::test]
    async fn a_disc_is_checked_by_an_administrator() {
        let k = Fixed(vec![answer(vec![])]);
        let body = || CheckBody { crawl: false, damage: false, run: None };
        let line = Line::new();
        let a = do_check(&Fake::as_person("1", true), &k, &line, "7", body()).await.expect("an answer");
        assert!(a.0.ok);
        assert_eq!(do_check(&Fake::as_person("2", false), &k, &line, "7", body()).await.err().map(|p| p.status), Some(403));
        assert_eq!(do_check(&Fake::default(), &k, &line, "7", body()).await.err().map(|p| p.status), Some(401));
        assert_eq!(do_check(&Fake::as_person("1", true), &k, &line, "8", body()).await.err().map(|p| p.status), Some(404));
    }

    /// Checks that say what they were asked and how many ran at once.
    #[derive(Default)]
    struct Counted {
        damage: AtomicBool,
        running: AtomicUsize,
        most: AtomicUsize,
    }

    impl Checks for Counted {
        async fn check(&self, _: &Item, _: DiscOptions, damage: bool, _: Option<String>) -> Result<CheckAnswer, Problem> {
            self.damage.store(damage, Ordering::SeqCst);
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            self.running.fetch_sub(1, Ordering::SeqCst);
            answer(vec![])
        }
        async fn discs(&self) -> Result<Vec<Item>, Problem> {
            Ok(vec![Item { id: "7".into(), title: "Disc 7".into(), ..Default::default() }])
        }
    }

    #[tokio::test]
    async fn the_body_asks_for_the_damage_scan() {
        let k = Counted::default();
        let b: CheckBody = serde_json::from_value(json!({"damage": true})).unwrap();
        let a = do_check(&Fake::as_person("1", true), &k, &Line::new(), "7", b).await.unwrap();
        assert!(a.0.ok && k.damage.load(Ordering::SeqCst));
        let a: Value = serde_json::from_str(include_str!("../../../api.json")).unwrap();
        assert_eq!(a["components"]["schemas"]["CheckRequest"]["properties"]["damage"]["type"], "boolean");
    }

    #[test]
    fn a_check_rests_while_anyone_plays() {
        let line = Line::new();
        crate::check::playing(&line, &json!({"playing": 2}));
        assert!(line.is_busy());
        crate::check::playing(&line, &json!({"playing": 0}));
        assert!(!line.is_busy());
        crate::check::playing(&line, &json!({}));
        assert!(!line.is_busy(), "nothing said is nobody playing");
        let w: Value = serde_json::from_str(include_str!("../../../witty.json")).unwrap();
        assert!(w["events"]["subscribe"].as_array().unwrap().iter().any(|e| e == "activity.changed"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn disc_checks_run_one_at_a_time() {
        let (k, line, admin) = (Counted::default(), Line::new(), Fake::as_person("1", true));
        let one = || do_check(&admin, &k, &line, "7", CheckBody::default());
        let lib = || do_library_check(&k, &line);
        let (a, b, c, d) = tokio::join!(one(), one(), one(), lib());
        assert!(a.is_ok() && b.is_ok() && c.is_ok() && d.unwrap().ok);
        assert_eq!(k.most.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_check_past_a_full_line_is_answered_429() {
        let line: &'static Line = Box::leak(Box::new(Line::new()));
        let running = line.turn().await.unwrap();
        let waiting: Vec<_> = (0..MAX_WAITING).map(|_| tokio::spawn(async move { line.turn().await.map(drop) })).collect();
        while line.waiting() < MAX_WAITING {
            tokio::task::yield_now().await;
        }
        let k = Counted::default();
        let p = do_check(&Fake::as_person("1", true), &k, line, "7", CheckBody::default()).await.unwrap_err();
        assert_eq!((p.status, p.code.as_str()), (429, "WB0429"));
        assert_eq!(do_library_check(&k, line).await.unwrap_err().status, 429);
        drop(running);
        for w in waiting {
            w.await.unwrap().unwrap();
        }
        assert!(do_check(&Fake::as_person("1", true), &k, line, "7", CheckBody::default()).await.is_ok(), "the line moves on");
    }

    #[tokio::test]
    async fn the_hosts_disc_check_says_which_discs_have_problems() {
        let bad = Finding::new(Severity::Problem, "This Blu-ray is encrypted", "x");
        let fixed = Finding { fix: "Use a clear copy.".into(), ..bad.clone() };
        let line = Line::new();
        let r = do_library_check(&Fixed(vec![]), &line).await.unwrap();
        assert_eq!((r.ok, r.detail.as_deref()), (true, Some("The library has no Blu-rays to check.")));
        let r = do_library_check(&Fixed(vec![answer(vec![Finding::new(Severity::Warn, "w", "x")])]), &line).await.unwrap();
        assert_eq!((r.ok, r.detail.as_deref()), (true, Some("1 Blu-ray checked, none has a problem.")));
        let r = do_library_check(&Fixed(vec![answer(vec![]), answer(vec![fixed]), Err(Problem::new(422, "X", "t", "can't read"))]), &line)
            .await
            .unwrap();
        assert!(!r.ok);
        assert_eq!(r.detail.as_deref(), Some("Disc 1: This Blu-ray is encrypted\nDisc 2: can't read"));
        assert_eq!(r.fix.as_deref(), Some("Use a clear copy."));
    }

    #[tokio::test]
    async fn the_library_check_takes_every_page_of_both_kinds() {
        let page = |kind: &'static str, cursor: Option<String>| async move {
            let at: usize = cursor.map_or(0, |c| c.parse().unwrap());
            let item = |i: usize| Item { id: format!("{kind}-{i}"), kind: kind.into(), ..Default::default() };
            Ok(((at..at + 2).map(item).collect(), (at < 40).then(|| (at + 2).to_string())))
        };
        let all = crate::check::every_disc(page).await.unwrap();
        assert_eq!(all.len(), 84);
        assert_eq!(all.iter().map(|i| &i.id).collect::<std::collections::BTreeSet<_>>().len(), 84);
        let broken = |_: &'static str, _: Option<String>| async { Err(Problem::new(503, "X", "t", "gone")) };
        assert_eq!(crate::check::every_disc(broken).await.unwrap_err().status, 503);
    }

    /// A check whose request goes away stops instead of reading the rest of the disc.
    #[tokio::test]
    async fn a_check_stops_when_its_request_goes_away() {
        use witty_bluray::diagnose::{Collector, Job};
        let job = Arc::new(Collector::default());
        let j = job.clone();
        let asked = async move {
            let _stop = crate::check::StopOnDrop(move || j.stop());
            std::future::pending::<()>().await;
        };
        assert!(tokio::time::timeout(std::time::Duration::from_millis(10), asked).await.is_err());
        assert!(job.stopped());
    }

    #[test]
    fn a_real_disc_is_checked_through_its_files() {
        let (s, _) = synth::small_disc(5);
        let dir = s.write_folder();
        let fs: Arc<dyn witty_disc_fs::DiscFs> = Arc::from(witty_disc_fs::open_path(dir.path()).unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let a = check_fs(fs, &DiscOptions::default(), None, move |f, _| s2.lock().unwrap().push(f));
        assert!(a.ok && !a.scrambled && a.findings.len() > 3, "{a:?}");
        assert!(seen.lock().unwrap().windows(2).all(|w| w[0] <= w[1]), "progress only goes forward");
    }

    /// A path an administrator picked goes through WittyDisc's check with this module's engine.
    #[test]
    fn a_picked_folder_is_checked_by_the_engine() {
        use witty_disc_check::{DiscKind, NoRest, PathOptions, check_path};
        let (s, _) = synth::small_disc(5);
        let dir = s.write_folder();
        let look = |path: &std::path::Path| {
            let engine = Some(crate::check::engine(DiscOptions { crawl: true, ..Default::default() }, true, false));
            let job = witty_disc_check::Collector::default();
            check_path(&job, &NoRest, path, PathOptions { damage: true, want: Some(DiscKind::Bluray), engine })
        };
        let r = look(dir.path());
        assert!(r.kind == DiscKind::Bluray && r.refused.is_empty() && r.findings.len() > 3, "{r:?}");
        assert_eq!(r.findings[0].title, "This is a Blu-ray");
        let none = tempfile::tempdir().unwrap();
        assert_eq!(look(none.path()).findings[0].title, "No disc here");
    }

    /// A disc its host knows by no name is named by the check, with the name in the disc's own metadata; a
    /// disc the host already names (a folder's name) gets no other name from the check.
    #[test]
    fn a_check_names_a_disc_from_its_metadata() {
        let (mut s, _) = synth::small_disc(5);
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<disclib xmlns="urn:BDA:bdmv;disclib"><di:discinfo xmlns:di="urn:BDA:bdmv;discinfo">
<di:title><di:name>Sample Disc</di:name><di:numSets>1</di:numSets></di:title></di:discinfo></disclib>"#;
        s.extra.insert("BDMV/META/DL/bdmt_eng.xml".into(), xml.as_bytes().to_vec());
        let dir = s.write_folder();
        // The disc as the host serves an item's files, from an item with no title.
        let mut paths = Vec::new();
        let mut todo = vec![dir.path().to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    paths.push(p);
                }
            }
        }
        let mut files = Vec::new();
        let mut bytes = Vec::new();
        for p in &paths {
            let rel = p.strip_prefix(dir.path()).unwrap().to_string_lossy().replace('\\', "/");
            let b = std::fs::read(p).unwrap();
            files.push(ItemFile {
                index: files.len() as i64,
                name: rel.clone(),
                size: b.len() as i64,
                mime: None,
                path: format!("Disc/{rel}"),
                modified: None,
                folder: Default::default(),
            });
            bytes.push(b);
        }
        let item = Item { id: "7".into(), files, ..Default::default() };
        let make = |i: i64, size: u64| -> Arc<dyn Image> { Arc::new(Reader::new(Mem(bytes[i as usize].clone(), Arc::default()), size)) };
        let fs: Arc<dyn witty_disc_fs::DiscFs> = Arc::from(open_with(&item, make).unwrap());
        assert_eq!(fs.label(), "", "an item with no title gave the disc a name");
        let a = check_fs(fs, &DiscOptions::default(), None, |_, _| {});
        assert!(a.ok, "{a:?}");
        assert_eq!(a.label, "Sample Disc", "the check did not name the disc from its metadata");
        let folder: Arc<dyn witty_disc_fs::DiscFs> = Arc::from(witty_disc_fs::open_path(dir.path()).unwrap());
        let named = check_fs(folder, &DiscOptions::default(), None, |_, _| {});
        assert_eq!(named.label, "", "a disc its host names was named again");
    }

    /// Asked for, the check reads every sector last, with the shared scan and the Blu-ray stream framing.
    #[test]
    fn a_check_compares_with_libbluray_when_it_has_its_reading() {
        let (s, _) = synth::small_disc(5);
        let dir = s.write_folder();
        let fs = || -> Arc<dyn witty_disc_fs::DiscFs> { Arc::from(witty_disc_fs::open_path(dir.path()).unwrap()) };
        let titles = |a: &crate::check::CheckAnswer| a.findings.iter().map(|f| f.title.clone()).collect::<Vec<_>>();
        let plain = check_fs(fs(), &DiscOptions::default(), None, |_, _| {});
        assert!(!titles(&plain).iter().any(|t| t.contains("libbluray")), "{:?}", titles(&plain));
        // A libbluray that reads the disc as WittyBluray does: every playlist's length, chapters and angles,
        // and the same feature.
        let d = witty_bluray::open::open_fs(witty_disc_fs::open_path(dir.path()).unwrap()).unwrap();
        let alone = d.analyze(&witty_bluray::RankOptions::default());
        let read: Vec<witty_bluray::libbluray::TitleInfo> = d
            .playlists
            .iter()
            .map(|(n, pl)| witty_bluray::libbluray::TitleInfo {
                playlist: *n,
                duration: d.playlist_duration(pl),
                chapters: pl.chapters().unwrap_or_default().len() as i32,
                angles: pl.items.iter().map(|i| i.angles.len()).fold(1, usize::max) as i32,
                ..Default::default()
            })
            .collect();
        let other = *d.playlists.keys().find(|n| Some(**n) != alone.main).expect("a second playlist");
        let same = witty_bluray::libbluray::Info { version: "1.3.4".into(), titles: read, main: alone.main };
        let o = DiscOptions { libbluray: Some(same.clone()), ..Default::default() };
        let a = check_fs(fs(), &o, None, |_, _| {});
        let f = a.findings.iter().find(|f| f.title.starts_with("libbluray")).expect("the comparison");
        assert_eq!((f.severity, f.title.as_str()), (Severity::Ok, "libbluray reads the playlists the same way"), "{:?}", titles(&a));
        assert!(f.what.contains("1.3.4"), "{f:?}");
        // One that disagrees on the feature and on a length: each difference is listed, and the ranking is
        // less sure of its pick.
        let mut differs = same.clone();
        differs.main = Some(other);
        differs.titles[0].duration += 600.0;
        let o = DiscOptions { libbluray: Some(differs.clone()), ..Default::default() };
        let a = check_fs(fs(), &o, None, |_, _| {});
        let f = a.findings.iter().find(|f| f.title.starts_with("libbluray")).expect("the comparison");
        assert_eq!((f.severity, f.title.as_str()), (Severity::Info, "libbluray reads some of this disc differently"), "{:?}", titles(&a));
        let listed = f.details.join("\n");
        assert!(listed.contains("disc main") && listed.contains("duration"), "{listed}");
        let agreed = d.analyze(&witty_bluray::RankOptions { second_opinion: Some(same.second_opinion()), ..Default::default() });
        let doubted = d.analyze(&witty_bluray::RankOptions { second_opinion: Some(differs.second_opinion()), ..Default::default() });
        // This disc's pick is so plain that its confidence is at the most (0.99) whatever is weighed, so the
        // weighing is told by its reasons: agreeing adds, a different feature takes away.
        assert!(agreed.why.iter().any(|w| w == "libbluray 1.3.4 picks the same feature."), "{:?}", agreed.why);
        let against = format!("libbluray 1.3.4 picks playlist {other:05}");
        assert!(doubted.why.iter().any(|w| w.starts_with(&against)), "{:?}", doubted.why);
        assert!(doubted.confidence <= alone.confidence && alone.confidence <= agreed.confidence);
        let _ = d.close();
        // When libbluray can't be asked, the check says why.
        let n = crate::check::not_compared(crate::libbluray_link::ENCRYPTED);
        assert_eq!(n.title, "libbluray didn't compare this disc");
        assert!(n.severity == Severity::Info);
        // An encrypted disc is refused before anything is asked: the process is never reached here.
        std::fs::create_dir_all(dir.path().join("AACS")).unwrap();
        std::fs::write(dir.path().join("AACS/Unit_Key_RO.inf"), [0u8; 64]).unwrap();
        let why = crate::check::libbluray_reading(witty_disc_fs::open_path(dir.path()).unwrap()).unwrap_err();
        assert_eq!(why, crate::libbluray_link::ENCRYPTED);
    }

    #[test]
    fn a_damage_check_reads_the_whole_disc_last() {
        let (s, _) = synth::small_disc(5);
        let dir = s.write_folder();
        let fs: Arc<dyn witty_disc_fs::DiscFs> = Arc::from(witty_disc_fs::open_path(dir.path()).unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let mut o = DiscOptions::default();
        let from = crate::check::bar(&mut o, true);
        let plain = check_fs(fs.clone(), &o, None, |_, _| {});
        let a = check_fs(fs, &o, Some((from, &NoRest)), move |f, note| s2.lock().unwrap().push((f, note.to_owned())));
        assert_eq!(a.findings[..plain.findings.len()], plain.findings[..], "the scan comes after the rest");
        let scan = &a.findings[plain.findings.len()..];
        assert!(!scan.is_empty(), "{a:?}");
        let seen = seen.lock().unwrap();
        let at = seen.iter().position(|(_, n)| n == "Reading the whole disc to look for damage").expect("the scan's step");
        assert_eq!(seen[at].0, crate::check::CRAWL_FROM);
        assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0), "progress only goes forward");
        // With the crawl, the scan comes after it on the bar.
        let mut o = DiscOptions { crawl: true, ..Default::default() };
        assert_eq!(crate::check::bar(&mut o, true), crate::check::DAMAGE_AFTER_CRAWL);
        assert_eq!((o.from, o.to), (crate::check::CRAWL_FROM, crate::check::DAMAGE_AFTER_CRAWL));
    }

    #[test]
    fn the_manifest_declares_the_check() {
        let w: Value = serde_json::from_str(include_str!("../../../witty.json")).unwrap();
        assert_eq!(w["extends"]["checks"][0]["id"], "disc");
        let a: Value = serde_json::from_str(include_str!("../../../api.json")).unwrap();
        assert_eq!(a["paths"]["/discs/{item}/check"]["post"]["operationId"], "checkDisc");
        assert_eq!(a["paths"]["/discs/{item}/check"]["post"]["x-witty-auth"], "admin");
    }
}

/// DSC-026: every row that plays carries `playRoute` to the module's disc player, and the film's
/// row starts from the resume point the source was asked with.
#[test]
fn rows_that_play_carry_play_route() {
    let info = Fixed::info(Want { page: true });
    let none = Labels::default();
    let ask_with = |t: Option<Value>, source: &str, q: &str| {
        let mut params = BTreeMap::from([("item".to_string(), json!("7"))]);
        if let Some(t) = t {
            params.insert("t".into(), t);
        }
        let req = SourceRequest { params, limit: Some(5000), ..Default::default() };
        let r = Rows { source, item: "7", info: &info, labels: &none, choice: None, who: a_viewer(), req: &req, disc_query: q };
        sections::answer(&r).items.into_iter().map(|m| json!(m)).collect::<Vec<Value>>()
    };
    let ask = |t: Option<Value>, source: &str| ask_with(t, source, "");
    // The disc's own settings (WittyDisc's play_query): Play starts as they say, and every row keeps the effects.
    let f = ask_with(None, "wittybluray.feature", "mode=menu&fx=off");
    assert_eq!(f[0]["playRoute"], "/play/disc/wittybluray/7?mode=menu&fx=off");
    assert_eq!(f[1]["route"], "/play/disc/wittybluray/7?mode=title&ttn=2&chapter=1&fx=off");
    let f = ask_with(None, "wittybluray.feature", "fx=on");
    assert_eq!(f[0]["route"], "/play/disc/wittybluray/7?mode=title&fx=on");
    let f = ask(None, "wittybluray.feature");
    assert_eq!(f[0]["playRoute"], "/play/disc/wittybluray/7?mode=title");
    let f = ask(Some(json!("1200.5")), "wittybluray.feature");
    assert_eq!(f[0]["playRoute"], "/play/disc/wittybluray/7?mode=title&ttn=2&t=1200");
    // Only the film resumes; a scene starts where it starts.
    assert_eq!(f[1]["playRoute"], f[1]["route"]);
    let s = ask(Some(json!(1200)), "wittybluray.scenes");
    assert!(s.iter().all(|r| r["playRoute"] == r["route"] && r["route"].as_str().unwrap().starts_with(sections::PLAY)), "{s:?}");
    // A row that plays has one; a row that doesn't (the reason itself) has none.
    let why = ask(None, "wittybluray.why");
    assert!(
        why.iter().all(|r| r.get("playRoute") == r.get("route").filter(|x| x.as_str().is_some_and(|x| x.starts_with(sections::PLAY)))),
        "{why:?}"
    );
    assert!(why[0].get("playRoute").is_none() && why[1]["playRoute"] == "/play/disc/wittybluray/7?mode=title&ttn=2", "{why:?}");
}

/// DSC-024/025: witty.json carries WittyDisc's dialog views and their item actions exactly as
/// `manifest_fragment` gives them, and the build wrote the views where their roots point.
#[test]
fn manifest_has_the_disc_dialogs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let m: Value = serde_json::from_slice(&std::fs::read(root.join("witty.json")).unwrap()).unwrap();
    let f = witty_disc_routes::manifest_fragment("views", engine_glue::KINDS);
    for (name, view) in f["views"].as_object().unwrap() {
        assert_eq!(&m["views"][name], view, "view {name}");
        assert!(root.join(view["root"].as_str().unwrap()).join("index.html").is_file(), "{name} written");
    }
    for a in f["extends"]["actions"].as_array().unwrap() {
        assert!(m["extends"]["actions"].as_array().unwrap().contains(a), "action {}", a["id"]);
        assert_eq!(a["admin"], true, "a viewer is offered neither");
    }
}

/// `wittybluray:diagnose` is offered for a Blu-ray's folder and images, answered by `main`, with its options.
#[test]
fn manifest_offers_a_diagnose() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let m: Value = serde_json::from_slice(&std::fs::read(root.join("witty.json")).unwrap()).unwrap();
    let d = &m["extends"]["diagnose"];
    assert_eq!((d["process"].as_str(), d["kinds"][0]["markers"][0].as_str()), (Some("main"), Some("BDMV")));
    assert!(m["processes"]["main"]["permissions"].as_array().unwrap().iter().any(|p| p == "diagnose"));
    assert!(m["events"]["subscribe"].as_array().unwrap().iter().any(|e| e == "task.cancelled"));
    let o: Value = serde_json::from_slice(&std::fs::read(root.join(d["options"].as_str().unwrap())).unwrap()).unwrap();
    assert_eq!((&o["properties"]["damage"]["default"], &o["properties"]["crawl"]["default"]), (&json!(true), &json!(false)));
}

/// The shared feature disc.playback is offered as WittyDisc's fragment says, with its contract on disk.
#[test]
fn manifest_offers_disc_playback() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let m: Value = serde_json::from_slice(&std::fs::read(root.join("witty.json")).unwrap()).unwrap();
    let f = witty_disc_routes::playback::manifest_fragment(witty_disc_routes::playback::BLURAY);
    for p in f["provides"].as_array().unwrap() {
        assert!(m["provides"].as_array().unwrap().contains(p), "provides {p}");
        assert!(root.join(p["contract"].as_str().unwrap()).is_file(), "the contract is written");
    }
    let caps: Vec<&str> = m["permissions"].as_array().unwrap().iter().filter_map(|p| p["capability"].as_str()).collect();
    assert!(caps.contains(&"features.provide"), "{caps:?}");
}

/// Describing a Blu-ray sets its play route to this module's player; anything else is left alone,
/// and a refusal (another module owns the link) is not an error.
#[test]
fn describe_sets_a_blurays_play_route() {
    use witty::module::Describe;
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let asked = std::sync::Mutex::new(vec![]);
    let set = |answer: Result<(), Problem>| {
        let asked = &asked;
        move |item: String, route: String| {
            asked.lock().unwrap().push((item, route));
            std::future::ready(answer)
        }
    };
    let none = |_: String| std::future::ready(Ok::<_, Problem>(witty_disc_routes::DiscSettings::default()));
    let d = |item: &str, kind: &str| Describe {
        item: item.into(),
        library: "films".into(),
        kind: kind.into(),
        path: "Films/Disc".into(),
        ..Default::default()
    };
    for kind in ["bluray-iso", "bluray-folder"] {
        let got = rt.block_on(crate::scan::describe(&d("7", kind), none, set(Ok(()))));
        assert_eq!(got.unwrap(), witty::module::Described::default());
    }
    let refused = Problem { status: 409, code: "WM4009".into(), ..Default::default() };
    assert!(rt.block_on(crate::scan::describe(&d("8", "bluray-iso"), none, set(Err(refused)))).is_ok());
    let broken = Problem { status: 503, code: "WM5000".into(), ..Default::default() };
    assert!(rt.block_on(crate::scan::describe(&d("10", "bluray-iso"), none, set(Err(broken)))).is_err(), "the host failing is an error");
    rt.block_on(crate::scan::describe(&d("9", "dvd-iso"), none, set(Ok(())))).unwrap();
    rt.block_on(crate::scan::describe(&d("../x", "bluray-iso"), none, set(Ok(())))).unwrap();
    // The disc's saved settings make the route's query.
    let own = |content: &str| {
        let own = witty_disc_routes::DiscSettings { content: content.into(), play_mode: "title".into(), insert_fx: "off".into() };
        move |_: String| std::future::ready(Ok::<_, Problem>(own))
    };
    rt.block_on(crate::scan::describe(&d("11", "bluray-iso"), own(""), set(Ok(())))).unwrap();
    // DSC-024: what an administrator said is on the disc is told with it.
    for (content, want) in [("movie", "Movie"), ("tv", "TV series")] {
        let ignored = |_: String, _: String| std::future::ready(Ok(()));
        let got = rt.block_on(crate::scan::describe(&d("11", "bluray-iso"), own(content), ignored)).unwrap();
        assert_eq!(got.fields.get("content").and_then(Value::as_str), Some(want));
    }
    let asked = asked.into_inner().unwrap();
    let route = "/play/disc/wittybluray/";
    let mut want: Vec<(String, String)> =
        [("7", "bluray-iso"), ("7", "bluray-folder"), ("8", ""), ("10", "")].map(|(i, _)| (i.to_owned(), format!("{route}{i}"))).into();
    want.push(("11".into(), format!("{route}11?mode=title&fx=off")));
    assert_eq!(asked, want);
    let m: Value = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../witty.json")).unwrap()).unwrap();
    assert_eq!(m["extends"]["scan"]["describe"], true);
    assert_eq!(m["extends"]["scan"]["facets"], json!([witty_disc_routes::content_facet()]));
    assert!(m["extends"]["scan"].get("identify").is_none(), "the host keeps claiming disc items");
    let kinds: Vec<&str> = m["extends"]["scan"]["libraryKinds"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(kinds, crate::scan::LIBRARY_KINDS);
    assert!(m["permissions"].as_array().unwrap().iter().any(|p| p["capability"] == "library.write"));
}

/// On the SDK's test host: a Blu-ray this module described gets its play route, and one whose route
/// another module set keeps it (403 WM4009, left alone, not an error).
#[test]
fn describe_on_the_host_sets_or_leaves_the_play_route() {
    use witty::host::GetItemParams;
    use witty::module::Describe;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let c = witty_manifest::check(&root, None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let disc = |o: witty_host::Options, id: &str| {
        o.item_files(id, "films", "bluray-folder", "A disc", vec![("BDMV/index.bdmv".into(), b"INDX0200".to_vec())])
    };
    let o = witty_host::Options::new(&root, c.manifest.unwrap(), c.routes, Default::default());
    let o = disc(disc(o, "7"), "8").described(&["7", "8"]).play_route_by("8", "other", "/play/disc/other/8");
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let h = witty_host::WittyHost::start(o).unwrap();
        // Only what the manifest grants for this: reading items and setting their route.
        let c = h.client_with(None, &["library.read".to_owned(), "library.write".to_owned()]);
        let describe = async |id: &str| {
            let d = Describe {
                item: id.into(),
                library: "films".into(),
                kind: "bluray-folder".into(),
                path: "Films/Disc".into(),
                ..Default::default()
            };
            let c = c.clone();
            crate::scan::describe(
                &d,
                |_| async { Ok(witty_disc_routes::DiscSettings::default()) },
                |item, route| async move { c.set_play_route(&item, &witty::host::PlayRoute { route }).await },
            )
            .await
        };
        let shown = async |id: &str| c.get_item(id, &GetItemParams::default()).await.unwrap().play_route;
        describe("7").await.unwrap();
        assert_eq!(shown("7").await.as_deref(), Some("/play/disc/wittybluray/7"));
        let p = c.set_play_route("8", &witty::host::PlayRoute { route: "/play/disc/wittybluray/8".into() }).await.unwrap_err();
        assert_eq!((p.status, p.code.as_str()), (403, "WM4009"), "the host refuses it");
        describe("8").await.expect("a refusal is not an error");
        assert_eq!(shown("8").await.as_deref(), Some("/play/disc/other/8"), "the other module's link stays");
        h.stop().await;
    });
}

/// The page's rows for one source, over a disc whose ranking the test gives.
fn ranked_rows(rank: crate::model::Rank, source: &str) -> Vec<Value> {
    let mut info = Fixed::info(Want { page: true });
    info.rank = Some(rank);
    let none = Labels::default();
    let req = SourceRequest { params: BTreeMap::from([("item".to_string(), json!("7"))]), limit: Some(5000), ..Default::default() };
    let r = Rows { source, item: "7", info: &info, labels: &none, choice: None, who: a_viewer(), req: &req, disc_query: "" };
    sections::answer(&r).items.into_iter().map(|m| json!(m)).collect()
}

/// BLU-011: a TV disc's episodes, one row each in viewing order, with its length and where it starts in
/// the play-all playlist; each row plays that episode.
#[test]
fn episodes_rows_are_in_viewing_order_with_length_and_start() {
    use crate::model::Episode;
    let base = Fixed::info(Want { page: true }).rank.unwrap();
    let part = |index: u32, start: f64, len: f64| Episode {
        index,
        ttn: 5,
        duration_sec: len,
        start_sec: start,
        item: index,
        part: true,
        ..Default::default()
    };
    let rank = crate::model::Rank {
        play_all: Some(5),
        episodes: vec![
            part(1, 0.0, 2400.0),
            part(2, 2400.0, 2460.0),
            part(3, 4860.0, 2400.0),
            Episode { index: 4, ttn: 9, duration_sec: 1500.0, ..Default::default() },
        ],
        ..base.clone()
    };
    let rows = ranked_rows(rank, "wittybluray.episodes");
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["episode-1", "episode-2", "episode-3", "episode-4"]);
    let titles: Vec<&str> = rows.iter().map(|r| r["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Episode 1", "Episode 2", "Episode 3", "Episode 4"]);
    let at =
        |sec: f64, len: f64| sections::join_words(&[&sections::length_words(len), &format!("from {} of playlist 5", sections::clock(sec))]);
    assert_eq!(rows[0]["subtitle"], at(0.0, 2400.0));
    assert_eq!(rows[1]["subtitle"], at(2400.0, 2460.0));
    assert_eq!(rows[2]["subtitle"], at(4860.0, 2400.0));
    assert_eq!(rows[3]["subtitle"], sections::join_words(&[&sections::length_words(1500.0), "playlist 9"]));
    assert!(rows[1]["subtitle"].as_str().unwrap().contains("40:00"), "{rows:?}");
    // Each row names the playlist, and where in it an episode starts that has none of its own.
    for (r, q) in rows.iter().zip(["ttn=5&t=0", "ttn=5&t=2400", "ttn=5&t=4860", "ttn=9"]) {
        let route = format!("/play/disc/wittybluray/7?mode=title&{q}");
        assert_eq!((r["route"].as_str(), r["playRoute"].as_str()), (Some(route.as_str()), Some(route.as_str())));
    }
    assert!(ranked_rows(base, "wittybluray.episodes").is_empty(), "a film has no episodes");
}

/// BLU-012: the other ways to see the film, one row each with its label and length, and none when Play
/// already plays the only one.
#[test]
fn other_versions_rows_only_when_there_are_several() {
    use crate::model::Version;
    let base = Fixed::info(Want { page: true }).rank.unwrap();
    let film =
        Version { kind: "edition".into(), ttn: 2, duration_sec: 5400.0, label: "theatrical".into(), main: true, ..Default::default() };
    let one = crate::model::Rank { versions: vec![film.clone()], ..base.clone() };
    assert!(ranked_rows(one, "wittybluray.versions").is_empty(), "one version: nothing else to see");
    let several = crate::model::Rank {
        versions: vec![
            film,
            Version { kind: "edition".into(), ttn: 3, duration_sec: 6600.0, label: "extended cut".into(), ..Default::default() },
            Version { kind: "angle".into(), ttn: 2, angle: 2, duration_sec: 5400.0, ..Default::default() },
        ],
        ..base
    };
    let rows = ranked_rows(several, "wittybluray.versions");
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(
        (rows[0]["title"].as_str(), rows[0]["subtitle"].as_str()),
        (Some("Extended cut"), Some(sections::length_words(6600.0).as_str()))
    );
    assert_eq!(rows[0]["route"], "/play/disc/wittybluray/7?mode=title&ttn=3");
    assert_eq!(
        (rows[1]["title"].as_str(), rows[1]["route"].as_str()),
        (Some("Playlist 2"), Some("/play/disc/wittybluray/7?mode=title&ttn=2&angle=2"))
    );
    assert!(rows.iter().all(|r| r["playRoute"] == r["route"]), "{rows:?}");
}

/// DSC-016, DSC-017, DSC-019 to DSC-022 (the Blu-ray half): the module's settings and their defaults: region A,
/// no age or country limit, the disc's own languages, low power off, Java menus on where they can be held and the package's own Java.
#[test]
fn settings_file_has_the_blu_ray_settings_and_defaults() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let s: Value = serde_json::from_slice(&std::fs::read(root.join("settings.json")).unwrap()).unwrap();
    let p = &s["properties"];
    for (k, d) in [
        ("region", json!("A")),
        ("age", json!(0)),
        ("country", json!("")),
        ("audioLanguage", json!("")),
        ("subtitleLanguage", json!("")),
        ("menuLanguage", json!("")),
        ("lowPower", json!(false)),
        ("bdj", json!("auto")),
    ] {
        assert_eq!(p[k]["default"], d, "{k}");
    }
    let regions: Vec<&str> = p["region"]["oneOf"].as_array().unwrap().iter().filter_map(|o| o["const"].as_str()).collect();
    assert_eq!(regions, ["A", "B", "C"]);
    assert_eq!(p["country"]["maxLength"], 2);
    for k in ["audioLanguage", "subtitleLanguage", "menuLanguage"] {
        assert_eq!(p[k]["maxLength"], crate::prefs::MAX_LANGUAGE, "{k}");
    }
    // No setting names a program or a library for the server to run.
    let names: Vec<&String> = p.as_object().unwrap().keys().collect();
    assert!(!names.iter().any(|n| n.to_lowercase().contains("path")), "{names:?}");
    let menus: Vec<&str> = p["bdj"]["oneOf"].as_array().unwrap().iter().filter_map(|o| o["const"].as_str()).collect();
    assert_eq!(menus, ["auto", "off"]);
    // With nothing set, the session has region A (register 1), and Java where this computer has it on by itself.
    let none = BTreeMap::new();
    let s = Prefs::from_values(&none, &none).session();
    let here = witty_bluray::bdj::here();
    assert_eq!((s.bluray_region, s.bluray_age, s.bdj), (1, 0, here.on));
    // The owner can turn them off, never on where they can't run.
    for (said, on) in [("on", here.on), ("off", false), ("auto", here.on)] {
        assert_eq!(Prefs::from_values(&vals(&[("bdj", json!(said))]), &none).bdj, on, "{said}");
    }
    assert_eq!(routes::off_here(here).is_empty(), here.on);
    let without = witty_bluray::bdj::Why::NoSecondWall;
    assert!(routes::off_here(witty_bluray::bdj::Here { on: false, why: without }).contains("can't run safely"));
}

// A disc read on from the host takes few requests, and holds half a megabyte at most.
#[test]
fn reading_on_asks_the_host_seldom() {
    let data: Vec<u8> = (0..4_000_000u32).map(|i| (i % 249) as u8).collect();
    let asked: Arc<std::sync::Mutex<Vec<(u64, usize)>>> = Arc::default();
    let r = witty_disc_fs::CachedImage::small(Reader::new(Mem(data.clone(), asked.clone()), data.len() as u64));
    let mut b = [0u8; 2048];
    for i in 0..1900usize {
        assert_eq!(r.read_at(&mut b, i as i64 * 2048).unwrap(), 2048);
        assert_eq!(b, data[i * 2048..(i + 1) * 2048], "sector {i}");
    }
    let asked = asked.lock().unwrap();
    assert!(asked.len() < 80, "{} requests", asked.len());
    assert!(asked.iter().all(|&(_, l)| l <= 512 * 1024));
}

#[test]
fn a_chapters_picture_is_taken_after_it_begins_and_never_of_one_colour() {
    assert_eq!(engine_glue::still_times(300.0, 7200.0), vec![304.0, 312.0, 330.0]);
    assert_eq!(engine_glue::still_times(0.0, 10.0), vec![4.0, 9.5], "never past the end");
    let black = vec![3u8; 640 * 360 * 3];
    assert!(engine_glue::same_nearly(&black, 3));
    let mut half = black.clone();
    half[..640 * 180 * 3].fill(200);
    assert!(!engine_glue::same_nearly(&half, 3));
    let mut speck = black;
    speck[..300].fill(255);
    assert!(engine_glue::same_nearly(&speck, 3), "a speck is still a black picture");
    assert!(!engine_glue::one_colour(b"not a picture"));
}
