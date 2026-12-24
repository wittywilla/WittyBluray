// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's own routes (`api.json`): a disc's page and analysis, an administrator's choice of film and
//! names for playlists and chapters, and what Java the menus run on. The disc-session routes (open,
//! presentation, actions, subtitles, overlays, close) are `witty-disc-routes`' and are mounted in [`router`]. Who may call each route is the host's to
//! check (`x-witty-auth`); the handlers check again, so a mistake in the manifest is not a hole.

use crate::{
    engine_glue::{Engine, Real, Want},
    host::{CxServer, Server, Who},
    libbluray_link::{ENCRYPTED, OFF},
    model::{Analysis, Choice, DiscInfo, Labels, SecondOpinion, SecondState},
    store,
};
use axum::body::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use witty::{
    Cx, Problem,
    host::Item,
    web::{Body, Json, Path, Router, delete, get, post, put},
};

/// The most a choice or a request to rank again may say.
pub const SMALL_BODY: usize = 4 << 10;
/// The most a list of names may say.
pub const LABELS_BODY: usize = 256 << 10;

fn not_admin() -> Problem {
    Problem::new(403, "WM2007", "Only for administrators", "an administrator does this").fix("Use an administrator's account.")
}

fn nobody() -> Problem {
    Problem::new(401, "WM2006", "Nobody is signed in", "a disc's page is for people with an account")
}

fn who<S: Server>(s: &S) -> Result<Who, Problem> {
    s.who().ok_or_else(nobody)
}

fn admin<S: Server>(s: &S) -> Result<Who, Problem> {
    who(s).and_then(|w| if w.admin { Ok(w) } else { Err(not_admin()) })
}

/// A Blu-ray item's kinds, as the host names them (`bluray-iso`, `bluray-folder`).
pub fn is_bluray(item: &Item) -> bool {
    item.kind.starts_with("bluray") || witty_disc_routes::is_ours(item, "wittybluray", crate::engine_glue::KINDS)
}

/// The item of a route's id, as the person asking: one that isn't theirs to see, or isn't a Blu-ray (a disc of
/// another module), is a 404.
pub async fn disc<S: Server>(s: &S, id: &str) -> Result<Item, Problem> {
    if !store::valid_id(id) {
        return Err(Problem::mismatch("the disc's id isn't one"));
    }
    let item = s.item(id).await?;
    if !is_bluray(&item) {
        return Err(Problem::new(404, "WM4001", "Not a Blu-ray", "no such disc"));
    }
    Ok(item)
}

/// Reads a request's body, at most `max` bytes, as JSON; an empty body is `None`.
pub async fn read_json<T: for<'a> Deserialize<'a>>(body: Body, max: usize, what: &str) -> Result<Option<T>, Problem> {
    let bytes: Bytes = axum::body::to_bytes(body, max)
        .await
        .map_err(|_| Problem::new(413, "WM3003", "The body is too large", format!("at most {} KB", max / 1024)))?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|_| Problem::mismatch(format!("expected {what}")))
}

/// Whether a libbluray can be asked for a second opinion of a disc, for an administrator: never of an encrypted
/// disc, and never asked of the `libbluray` process when the setting is off.
pub async fn second_state<E: Engine>(e: &E, scrambled: bool) -> SecondState {
    let enabled = e.second_enabled().await;
    if scrambled || !enabled {
        let reason = if scrambled { ENCRYPTED } else { OFF };
        return SecondState { enabled, available: false, version: String::new(), reason: reason.into() };
    }
    SecondState { enabled, ..e.second_found(false).await }
}

/// Fills in whether a libbluray can be asked, when an administrator is told.
async fn with_second<E: Engine>(e: &E, mut info: DiscInfo, who: &Who) -> DiscInfo {
    if who.admin {
        info.second = second_state(e, info.scrambled).await;
    }
    info
}

/// Which playlist is the film and why, for one person. An administrator is also told whether a libbluray can
/// be asked for a second opinion (`info.second`).
pub fn analysis(info: &DiscInfo, choice: Option<&Choice>, who: &Who) -> Analysis {
    Analysis {
        kind: "bluray".into(),
        ranked: info.rank.is_some(),
        pending: info.pending,
        main: choice.map_or(info.engine_main, |c| Some(c.ttn)),
        engine_main: info.engine_main,
        chosen: choice.cloned(),
        chosen_by: if choice.is_some() && who.admin { "admin".into() } else { String::new() },
        rank: info.rank.clone(),
        can_choose: who.admin,
        rank_error: info.rank_error.clone(),
        protected: info.scrambled,
        second_opinion: who.admin.then(|| info.second.clone()),
    }
}

/// GET /discs/{item}: the disc's page: the film first, with its chapters, then bonus features, then shortcuts
/// into the disc's menu, with why the film is the film.
pub async fn do_page<S: Server, E: Engine>(s: &S, e: &E, id: &str) -> Result<Json<Value>, Problem> {
    who(s)?;
    let item = disc(s, id).await?;
    let choice = store::choice(s, id).await?;
    let mut info = e.disc(&item, Want { page: true }).await?;
    if let Some(c) = &choice {
        info = info.with_main(c.ttn);
    }
    if info.scrambled {
        return Err(Problem::new(403, "WB0403", "This disc is encrypted", "This disc is encrypted, and encrypted discs aren't supported.")
            .fix("Nothing was changed or copied."));
    }
    let mut page = info.page.clone().ok_or_else(|| Problem::new(500, "WB0500", "The disc has no page", "the engine gave none"))?;
    store::labels(s, id).await?.apply(&mut page);
    let mut out = json!({"main": page.main, "extras": page.extras, "menus": page.menus, "rank": null});
    if let Some(hidden) = page.hidden {
        out["hidden"] = json!(hidden);
    }
    if let Some(rk) = &info.rank {
        let mut why = json!({"why": rk.why, "confidence": rk.confidence, "level": rk.level, "engineMain": rk.main, "decoys": rk.decoys});
        if let Some(c) = &choice {
            why["chosen"] = json!(c.ttn);
        }
        out["rank"] = why;
        if !rk.episodes.is_empty() {
            out["episodes"] = json!(rk.episodes);
        }
        if !rk.versions.is_empty() {
            out["versions"] = json!(rk.versions);
        }
    }
    Ok(Json(out))
}

/// GET /discs/{item}/analysis: anyone who may see the disc may read it; who chose is told to administrators only.
pub async fn do_analysis<S: Server, E: Engine>(s: &S, e: &E, id: &str) -> Result<Json<Analysis>, Problem> {
    let w = who(s)?;
    let item = disc(s, id).await?;
    let info = with_second(e, unreadable_is_an_answer(e.disc(&item, Want::default()).await)?, &w).await;
    Ok(Json(analysis(&info, store::choice(s, id).await?.as_ref(), &w)))
}

/// A disc the engine can't read is no failure of the route: the analysis says it has no ranking, and why.
fn unreadable_is_an_answer(r: Result<DiscInfo, Problem>) -> Result<DiscInfo, Problem> {
    match r {
        Err(p) if p.status == 422 => {
            Ok(DiscInfo { kind: "bluray".into(), rank_error: format!("{}: {}", p.title, p.detail), ..Default::default() })
        }
        other => other,
    }
}

/// What POST /discs/{item}/analysis may say.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RankBody {
    /// Ask libbluray to compare ("Compare with libbluray"): only when the setting
    /// `libbluray` is on. The ranking's second opinion says what it said, or why it said nothing.
    #[serde(default)]
    pub second_opinion: bool,
}

/// POST /discs/{item}/analysis {"secondOpinion": bool}: works the ranking out again, with a libbluray's second
/// opinion when asked for. Administrators only.
pub async fn do_rank<S: Server, E: Engine>(s: &S, e: &E, id: &str, body: RankBody) -> Result<Json<Analysis>, Problem> {
    let w = admin(s)?;
    let item = disc(s, id).await?;
    let off = body.second_opinion && !e.second_enabled().await;
    let mut info = unreadable_is_an_answer(e.rank_again(&item, body.second_opinion && !off).await)?;
    if off && let Some(r) = info.rank.as_mut() {
        r.second_opinion = Some(SecondOpinion { note: OFF.into(), ..Default::default() });
    }
    let info = with_second(e, info, &w).await;
    Ok(Json(analysis(&info, store::choice(s, id).await?.as_ref(), &w)))
}

/// What PUT /discs/{item}/choice says.
#[derive(Debug, Deserialize)]
pub struct ChooseBody {
    /// The title that is the film.
    pub ttn: Option<u32>,
}

/// PUT /discs/{item}/choice {"ttn": n}: n is the disc's film, for everyone. Administrators only.
pub async fn do_choose<S: Server, E: Engine>(s: &S, e: &E, id: &str, body: ChooseBody) -> Result<Json<Analysis>, Problem> {
    let w = admin(s)?;
    let ttn = body.ttn.ok_or_else(|| Problem::mismatch("Say which title: ttn."))?;
    let item = disc(s, id).await?;
    let info = e.disc(&item, Want { page: true }).await;
    // A playlist the disc doesn't have can't be the film; while the engine can't say, the choice is kept as given.
    if let Ok(i) = &info
        && !has_title(i, ttn)
    {
        return Err(Problem::mismatch("This disc has no such playlist."));
    }
    let was = info.as_ref().ok().and_then(|i| i.engine_main);
    let choice = Choice { ttn, by: w.id.clone(), at: now(), was };
    store::set_choice(s, id, &choice).await?;
    let info = with_second(e, info?, &w).await;
    Ok(Json(analysis(&info, Some(&choice), &w)))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Whether the disc has a playlist that can be the film: what its page is made of says, else its ranking.
fn has_title(i: &DiscInfo, ttn: u32) -> bool {
    match (&i.kit, &i.rank) {
        (Some(k), _) => k.chooseable.contains(&ttn),
        (None, Some(r)) if !r.candidates.is_empty() => r.candidates.iter().any(|c| c.ttn == ttn),
        _ => true,
    }
}

/// DELETE /discs/{item}/choice: the engine's pick is the film again. Administrators only.
pub async fn do_clear_choice<S: Server, E: Engine>(s: &S, e: &E, id: &str) -> Result<Json<Analysis>, Problem> {
    let w = admin(s)?;
    let item = disc(s, id).await?;
    store::clear_choice(s, id).await?;
    let info = with_second(e, e.disc(&item, Want::default()).await?, &w).await;
    Ok(Json(analysis(&info, None, &w)))
}

/// PUT /discs/{item}/labels: the names of a disc's playlists and chapters, for everyone. Administrators only.
pub async fn do_labels<S: Server>(s: &S, id: &str, body: Labels) -> Result<Json<Labels>, Problem> {
    admin(s)?;
    // The disc has to be one this person may see, and this module's.
    disc(s, id).await?;
    let kept = store::set_labels(s, id, &body).await?;
    Ok(Json(kept))
}

/// What GET /bdj/status says: whether a disc's Java menus can run on this server.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BdjStatus {
    /// The `bdj` setting is on.
    pub enabled: bool,
    /// The version of the module's Java, when it can run a disc's programs.
    pub version: String,
    /// Why not, when there is no Java or it can't run them.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// Why they are off here unless someone turns them on, in a sentence.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub off_here: String,
}

/// Why Java menus are off by default on this computer, for a person. Empty where they are on.
pub fn off_here(here: witty_bluray::bdj::Here) -> String {
    use witty_bluray::bdj::Why;
    if here.on {
        return String::new();
    }
    let why = match here.why {
        Why::NoSecondWall => "this computer can't keep a disc's programs away from everything else on it",
        _ => "running a disc's programs safely hasn't been tested on this kind of computer yet",
    };
    format!("Java menus are off here unless you turn them on: {why}. Those discs play their film. Turn them on only for discs you trust.")
}

/// GET /bdj/status: whether Java menus are on, and whether the module's Java can run them. Where it is on the
/// server's disk isn't told. Administrators only.
pub async fn do_bdj_status<S: Server, J: crate::engine_glue::JavaCheck>(s: &S, j: &J, enabled: bool) -> Result<Json<BdjStatus>, Problem> {
    admin(s)?;
    let mut st = BdjStatus { enabled, off_here: off_here(witty_bluray::bdj::here()), ..Default::default() };
    // Trying Java means running it, and nothing runs while Java menus are off.
    if enabled {
        match j.check().await {
            Ok(version) => st.version = version,
            Err(why) => st.error = why,
        }
    }
    Ok(Json(st))
}

/// GET /libbluray: whether a libbluray can be asked for a second opinion, for the server's settings: the
/// setting, and libbluray's version or why it can't be asked, asked of the `libbluray` process each time.
/// Without the `libraries` permission the process isn't started at all. Administrators only.
pub async fn do_libbluray<S: Server, E: Engine>(s: &S, e: &E) -> Result<Json<SecondState>, Problem> {
    admin(s)?;
    let enabled = e.second_enabled().await;
    Ok(Json(SecondState { enabled, ..e.second_found(true).await }))
}

async fn get_page(cx: Cx, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    do_page(&CxServer(&cx), &Real(&cx), &id).await
}
async fn get_analysis(cx: Cx, Path(id): Path<String>) -> Result<Json<Analysis>, Problem> {
    do_analysis(&CxServer(&cx), &Real(&cx), &id).await
}
async fn post_analysis(cx: Cx, Path(id): Path<String>, body: Body) -> Result<Json<Analysis>, Problem> {
    let b = read_json::<RankBody>(body, SMALL_BODY, "a JSON body").await?.unwrap_or_default();
    do_rank(&CxServer(&cx), &Real(&cx), &id, b).await
}
async fn put_choice(cx: Cx, Path(id): Path<String>, body: Body) -> Result<Json<Analysis>, Problem> {
    let b = read_json::<ChooseBody>(body, SMALL_BODY, "{\"ttn\": n}").await?.ok_or_else(|| Problem::mismatch("Say which title: ttn."))?;
    do_choose(&CxServer(&cx), &Real(&cx), &id, b).await
}
async fn delete_choice(cx: Cx, Path(id): Path<String>) -> Result<Json<Analysis>, Problem> {
    do_clear_choice(&CxServer(&cx), &Real(&cx), &id).await
}
async fn put_labels(cx: Cx, Path(id): Path<String>, body: Body) -> Result<Json<Labels>, Problem> {
    let b = read_json::<Labels>(body, LABELS_BODY, "{titles, chapters}")
        .await?
        .ok_or_else(|| Problem::mismatch("expected {titles, chapters}"))?;
    do_labels(&CxServer(&cx), &id, b).await
}

async fn get_libbluray(cx: Cx) -> Result<Json<SecondState>, Problem> {
    do_libbluray(&CxServer(&cx), &Real(&cx)).await
}

async fn get_bdj_status(cx: Cx) -> Result<Json<BdjStatus>, Problem> {
    let s = cx.host().get_settings().await?;
    let p = crate::prefs::Prefs::from_settings(&s);
    do_bdj_status(&CxServer(&cx), &crate::engine_glue::RealJava, p.bdj).await
}

/// The routes of `api.json`.
pub fn router() -> Router {
    // The disc sessions (open, presentation, action, close, menu pictures and sounds, subtitles) and their
    // limits are `witty-disc-routes`', mounted with WittyBluray's own opener and streamer (engine_glue.rs).
    crate::engine_glue::disc_routes()
        .route("/discs/{item}", get(get_page))
        .route("/discs/{item}/analysis", get(get_analysis).merge(post(post_analysis)))
        .route("/discs/{item}/choice", put(put_choice).merge(delete(delete_choice)))
        .route("/discs/{item}/labels", put(put_labels))
        .route("/discs/{item}/check", post(crate::check::post_check))
        .route("/bdj/status", get(get_bdj_status))
        .route("/libbluray", get(get_libbluray))
}
