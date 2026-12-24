// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The disc check as the module runs it. The check itself is the engine's
//! (`witty_bluray::diagnose`). Here it is offered three ways:
//!
//! - `POST /discs/{item}/check` (`checkDisc`, administrators): checks one disc and answers every finding. The body
//!   may carry a job's `run`: progress is then reported to the host through `cx.progress`, and the menu crawl, which
//!   can take minutes, is the last part of the bar.
//! - the host's diagnostics ask the `disc` check (`extends.checks`, `runCheck`): it checks the Blu-rays of the
//!   library, a few at a time, and says whether any of them has a problem.
//! - `wittybluray:diagnose` (`extends.diagnose`, administrators): checks a folder or an image picked by its path,
//!   in a library or not, through WittyDisc's shared check. The host lets the module read it for that task only.
//!
//! Asked for, a check also reads every sector (`damage`), with the scan disc modules share
//! (`witty_disc_check`) and its Blu-ray part, the stream files' framing. Checks wait in one [`LINE`]: one
//! at a time, eight waiting, and the next is answered 429. While the host is busy the line makes a
//! running scan rest after each read, so playback keeps most of the disk.

use crate::{
    host::{Server, Who},
    prefs::Prefs,
    reader,
    routes::{SMALL_BODY, read_json},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use std::{future::Future, sync::Arc};
use witty::{
    Cx, Problem,
    host::{DiagnoseReport, Item},
    module::{CheckResult, DiagnoseRequest},
};
use witty_bluray::diagnose::{self, Collector, DiscOptions, Finding, Severity, SharedFs};
use witty_disc_check::{
    DamageOptions, DiscKind, Engine, Line, LineError, M2ts, Rest,
    module::{self, Diagnose},
};

/// The line every check of this process waits in.
pub static LINE: Line = Line::new();
/// The host says how many are playing (`getActivity`, `activity.changed`): while anyone is, a running
/// check rests after each read.
pub fn playing(line: &Line, data: &serde_json::Value) {
    line.set_busy(data.get("playing").and_then(serde_json::Value::as_i64).unwrap_or(0) > 0);
}

/// Where the damage scan starts on the progress bar when the crawl comes before it.
pub const DAMAGE_AFTER_CRAWL: f64 = 0.6;

/// How many items one call for the library's Blu-rays asks for; the check goes on page after page to the end.
const PAGE: i64 = 200;
/// Where the long part of a check starts on the progress bar, when the crawl is asked for.
pub const CRAWL_FROM: f64 = 0.25;

/// What POST /discs/{item}/check may say.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckBody {
    /// Press every menu button (can take minutes).
    #[serde(default)]
    pub crawl: bool,
    /// Read every sector to look for damage (can take as long as copying the disc).
    #[serde(default)]
    pub damage: bool,
    /// The job's run, to report progress to.
    #[serde(default)]
    pub run: Option<String>,
}

/// What a check found out about one disc.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckAnswer {
    /// No finding is a problem.
    pub ok: bool,
    /// Some of the sampled video is encrypted.
    pub scrambled: bool,
    /// The disc's name, when the check had to find it.
    pub label: String,
    /// Everything found, in the order it was found.
    pub findings: Vec<Finding>,
}

/// Whether any finding is a problem.
pub fn is_ok(f: &[Finding]) -> bool {
    f.iter().all(|f| f.severity != Severity::Problem)
}

/// What checks a disc, as the module uses it.
pub trait Checks: Send + Sync {
    /// Checks the disc of an item. Progress goes to the job `run` when there is one.
    fn check(
        &self,
        item: &Item,
        o: DiscOptions,
        damage: bool,
        run: Option<String>,
    ) -> impl Future<Output = Result<CheckAnswer, Problem>> + Send;
    /// The Blu-rays of the library, as the person asking may see them.
    fn discs(&self) -> impl Future<Output = Result<Vec<Item>, Problem>> + Send;
}

/// The checks of this process.
pub struct Real<'a>(pub &'a Cx);

/// Checks a disc's files (blocking), reporting to the job. With `damage`, every sector is read last, from
/// `damage_from` on the progress bar, resting as `rest` says.
#[cfg(test)]
pub fn check_fs(
    fs: Arc<dyn witty_disc_fs::DiscFs>,
    o: &DiscOptions,
    damage: Option<(f64, &dyn Rest)>,
    progress: impl Fn(f64, &str) + Send + Sync + 'static,
) -> CheckAnswer {
    check_job(&Collector::with_progress(progress), fs, o, damage)
}

/// Checks a disc's files (blocking) with a job of the caller's, who can stop it. With `damage`, every sector is read
/// last, from the place given on the progress bar, resting as the line says.
pub fn check_job(job: &Collector, fs: Arc<dyn witty_disc_fs::DiscFs>, o: &DiscOptions, damage: Option<(f64, &dyn Rest)>) -> CheckAnswer {
    let out = diagnose::check(job, fs.clone(), o);
    if let Some((from, rest)) = damage
        && !diagnose::Job::stopped(job)
    {
        let o = DamageOptions { from, where_fn: Some(&out.where_fn), scrambled: out.scrambled, formats: vec![Box::new(M2ts::new())] };
        witty_disc_check::scan_damage(&Shared(job), rest, fs.as_ref(), o);
    }
    let findings = job.findings();
    CheckAnswer { ok: is_ok(&findings), scrambled: out.scrambled, label: job.label(), findings }
}

/// Stops a check when the request that asked for it goes away: cancelled by the host or the administrator, or
/// closed by the browser.
pub(crate) struct StopOnDrop<F: Fn()>(pub(crate) F);

impl<F: Fn()> Drop for StopOnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// The shared scan's reports, told to this check's job.
struct Shared<'a>(&'a Collector);

impl witty_disc_check::Job for Shared<'_> {
    fn step(&self, phase: &str, fraction: f64) {
        diagnose::Job::step(self.0, phase, fraction);
    }
    fn progress(&self, fraction: f64) {
        diagnose::Job::progress(self.0, fraction);
    }
    fn add(&self, f: witty_disc_check::Finding) {
        let severity = match f.severity {
            witty_disc_check::Severity::Ok => Severity::Ok,
            witty_disc_check::Severity::Info => Severity::Info,
            witty_disc_check::Severity::Warn => Severity::Warn,
            witty_disc_check::Severity::Problem => Severity::Problem,
        };
        diagnose::Job::add(self.0, Finding { severity, title: f.title, what: f.what, fix: f.fix, details: f.details, more: f.more });
    }
    fn stopped(&self) -> bool {
        diagnose::Job::stopped(self.0)
    }
}

/// Where the parts of a check go on the progress bar: the crawl, then the damage scan.
pub fn bar(o: &mut DiscOptions, damage: bool) -> f64 {
    if o.crawl {
        (o.from, o.to) = (CRAWL_FROM, if damage { DAMAGE_AFTER_CRAWL } else { 1.0 });
        DAMAGE_AFTER_CRAWL
    } else {
        CRAWL_FROM
    }
}

/// A check's turn in the line, or why there is none.
pub async fn turn(line: &Line) -> Result<witty_disc_check::Turn<'_>, Problem> {
    line.turn().await.map_err(no_turn)
}

fn no_turn(e: LineError) -> Problem {
    match e {
        LineError::Full => {
            Problem::new(429, "WB0429", "Too many disc checks are waiting", e.to_string()).fix("Try again when the others are done.")
        }
        LineError::Closed => Problem::new(503, "WB0503", "The module is stopping", e.to_string()).fix("Try again in a moment."),
    }
}

impl Checks for Real<'_> {
    async fn check(&self, item: &Item, mut o: DiscOptions, damage: bool, run: Option<String>) -> Result<CheckAnswer, Problem> {
        let host = self.0.host().clone();
        let cx = self.0.clone();
        let rt = tokio::runtime::Handle::current();
        let it = item.clone();
        // Whether the Java menus are on is the administrator's setting, and so is libbluray's second opinion.
        let mut second = false;
        if let Ok(s) = host.get_settings().await {
            let p = Prefs::from_settings(&s);
            (o.bdj, second) = (p.bdj, p.libbluray);
        }
        let from = bar(&mut o, damage);
        let told = rt.clone();
        let job = Arc::new(Collector::with_progress(move |done, note| {
            if let Some(run) = &run {
                let r = witty::module::JobRun { run: run.clone(), ..Default::default() };
                // A progress report that can't be made doesn't stop the check.
                let _ = told.block_on(cx.progress(&r, done, note));
            }
        }));
        let _stop = StopOnDrop({
            let job = job.clone();
            move || job.stop()
        });
        tokio::task::spawn_blocking(move || {
            let why_not = if second {
                match libbluray_reading(reader::open_item(&host, &rt, &it).map_err(unreadable)?) {
                    Ok(info) => {
                        o.libbluray = Some(info);
                        None
                    }
                    Err(why) => Some(why),
                }
            } else {
                None
            };
            let fs: Arc<dyn witty_disc_fs::DiscFs> = Arc::from(reader::open_item(&host, &rt, &it).map_err(unreadable)?);
            let mut answer = check_job(&job, fs, &o, damage.then_some((from, &LINE as &dyn Rest)));
            if let Some(why) = why_not {
                answer.findings.push(not_compared(&why));
            }
            Ok(answer)
        })
        .await
        .map_err(|e| unreadable(format!("the check stopped: {e}")))?
    }

    async fn discs(&self) -> Result<Vec<Item>, Problem> {
        let mut all = every_disc(|kind, cursor| async move {
            let p = witty::host::ListItemsParams { kind: Some(kind.into()), limit: Some(PAGE), cursor, ..Default::default() };
            let page = self.0.host().list_items(&p).await?;
            Ok((page.items, page.next))
        })
        .await?;
        // A disc the server named, or one the module's own scan claimed, is a film or a show to the host: it is
        // found by how it is kept, or by the module's word beside it.
        let mut seen: std::collections::HashSet<String> = all.iter().map(|i| i.id.clone()).collect();
        let kept = witty::host::ListItemsParams {
            r#where: Some(serde_json::json!({ "disc": crate::engine_glue::KINDS }).to_string()),
            ..Default::default()
        };
        let claimed = crate::engine_glue::KINDS.iter().map(|word| witty::host::ListItemsParams {
            module: Some("wittybluray".into()),
            module_kind: Some(word.to_string()),
            ..Default::default()
        });
        for ask in std::iter::once(kept).chain(claimed) {
            let mut cursor = None;
            loop {
                let p = witty::host::ListItemsParams { limit: Some(PAGE), cursor, ..ask.clone() };
                let page = self.0.host().list_items(&p).await?;
                // What the facet gives is a disc of ours by how it is kept, whatever its kind.
                let ours = |i: &Item| p.r#where.is_some() || crate::routes::is_bluray(i);
                all.extend(page.items.into_iter().filter(|i| ours(i) && seen.insert(i.id.clone())));
                match page.next {
                    Some(next) => cursor = Some(next),
                    None => break,
                }
            }
        }
        Ok(all)
    }
}

/// Every Blu-ray `page` gives, by kind of item and page by page. `page` takes the kind and where to go on, and
/// says where the next page starts, or `None` at the end.
pub async fn every_disc<P>(page: impl Fn(&'static str, Option<String>) -> P) -> Result<Vec<Item>, Problem>
where
    P: Future<Output = Result<(Vec<Item>, Option<String>), Problem>>,
{
    let mut all = Vec::new();
    for kind in ["bluray-iso", "bluray-folder"] {
        let mut cursor = None;
        loop {
            let (items, next) = page(kind, cursor).await?;
            all.extend(items.into_iter().filter(crate::routes::is_bluray));
            if next.is_none() {
                break;
            }
            cursor = next;
        }
    }
    Ok(all)
}

/// libbluray's reading of a disc for the check (blocking). An encrypted disc, or one with an AACS or BD+
/// folder, is refused here, before the libbluray process is asked or started (BLU-050).
pub fn libbluray_reading(fs: Box<dyn witty_disc_fs::DiscFs>) -> Result<witty_bluray::libbluray::Info, String> {
    let looks = crate::engine_glue::scrambled_fs(fs.as_ref());
    let d = witty_bluray::open::open_fs(fs).map_err(|e| e.to_string())?;
    let said = if looks || d.encrypted || witty_bluray::libbluray::allowed(&d).is_err() {
        Err(crate::libbluray_link::ENCRYPTED.to_owned())
    } else {
        crate::libbluray_link::reading(&d)
    };
    let _ = d.close();
    said
}

/// The check's line when libbluray was to be asked and couldn't be, in words.
pub fn not_compared(why: &str) -> Finding {
    Finding::new(Severity::Info, "libbluray didn't compare this disc", why)
}

fn unreadable(e: impl std::fmt::Display) -> Problem {
    Problem::new(422, "WB0422", "This disc can't be read", e.to_string())
}

/// POST /discs/{item}/check: checks one disc, in its turn. Administrators only.
pub async fn do_check<S: Server, K: Checks>(
    s: &S,
    k: &K,
    line: &Line,
    id: &str,
    body: CheckBody,
) -> Result<witty::web::Json<CheckAnswer>, Problem> {
    match s.who() {
        Some(Who { admin: true, .. }) => {}
        Some(_) => {
            return Err(
                Problem::new(403, "WM2007", "Only for administrators", "an administrator does this").fix("Use an administrator's account.")
            );
        }
        None => return Err(Problem::new(401, "WM2006", "Nobody is signed in", "a disc check is for administrators")),
    }
    let item = crate::routes::disc(s, id).await?;
    let o = DiscOptions { crawl: body.crawl, ..Default::default() };
    let _turn = turn(line).await?;
    Ok(witty::web::Json(k.check(&item, o, body.damage, body.run).await?))
}

/// The host's `disc` check: the library's Blu-rays, each checked without pressing buttons, as one turn in the
/// line. It says ok when none has a problem, and otherwise which discs and what is wrong with them.
pub async fn do_library_check<K: Checks>(k: &K, line: &Line) -> Result<CheckResult, Problem> {
    let discs = k.discs().await?;
    if discs.is_empty() {
        return Ok(CheckResult { ok: true, detail: Some("The library has no Blu-rays to check.".into()), fix: None });
    }
    let _turn = turn(line).await?;
    let mut lines = Vec::new();
    let mut fix = None;
    for item in &discs {
        // A disc that can't be read at all is a finding of its own, not the end of the check.
        let a = match k.check(item, DiscOptions::default(), false, None).await {
            Ok(a) => a,
            Err(p) => {
                lines.push(format!("{}: {}", item.title, p.detail));
                fix.get_or_insert_with(|| "Make a new copy of the disc.".to_string());
                continue;
            }
        };
        for f in a.findings.iter().filter(|f| f.severity == Severity::Problem) {
            lines.push(format!("{}: {}", item.title, f.title));
            if fix.is_none() && !f.fix.is_empty() {
                fix = Some(f.fix.clone());
            }
        }
    }
    if lines.is_empty() {
        let n = discs.len();
        let counted = if n == 1 { "1 Blu-ray".to_string() } else { format!("{n} Blu-rays") };
        return Ok(CheckResult { ok: true, detail: Some(format!("{counted} checked, none has a problem.")), fix: None });
    }
    Ok(CheckResult { ok: false, detail: Some(lines.join("\n")), fix })
}

pub(crate) async fn post_check(
    cx: Cx,
    witty::web::Path(id): witty::web::Path<String>,
    body: witty::web::Body,
) -> Result<witty::web::Json<CheckAnswer>, Problem> {
    let b = read_json::<CheckBody>(body, SMALL_BODY, "a JSON body").await?.unwrap_or_default();
    do_check(&crate::host::CxServer(&cx), &Real(&cx), &LINE, &id, b).await
}

pub(crate) async fn run_library_check(cx: Cx) -> Result<CheckResult, Problem> {
    do_library_check(&Real(&cx), &LINE).await
}

/// The engine's check, told to the shared one's job.
struct Told<'a>(&'a dyn witty_disc_check::Job, &'a dyn Rest);

impl diagnose::Job for Told<'_> {
    fn step(&self, phase: &str, fraction: f64) {
        self.0.step(phase, fraction);
    }
    fn progress(&self, fraction: f64) {
        self.0.progress(fraction);
    }
    fn add(&self, f: Finding) {
        let severity = match f.severity {
            Severity::Ok => witty_disc_check::Severity::Ok,
            Severity::Info => witty_disc_check::Severity::Info,
            Severity::Warn => witty_disc_check::Severity::Warn,
            Severity::Problem => witty_disc_check::Severity::Problem,
        };
        self.0.add(witty_disc_check::Finding { severity, title: f.title, what: f.what, fix: f.fix, details: f.details, more: f.more });
    }
    // The shared report has the name the disc's files gave it.
    fn set_label(&self, _: &str) {}
    fn rest(&self, spent: Duration) -> bool {
        self.1.rest(spent);
        !self.0.stopped()
    }
    fn stopped(&self) -> bool {
        self.0.stopped()
    }
}

/// The engine's check of a Blu-ray, for WittyDisc's check of a path. With `second`, libbluray is asked too.
pub fn engine(mut o: DiscOptions, damage: bool, second: bool) -> Engine<'static> {
    Box::new(move |job, rest, fs| {
        let told = Told(job, rest);
        let from = bar(&mut o, damage);
        let mut why_not = None;
        if second {
            match libbluray_reading(Box::new(SharedFs(fs.clone()))) {
                Ok(info) => o.libbluray = Some(info),
                Err(why) => why_not = Some(why),
            }
        }
        let out = diagnose::check(&told, fs.clone(), &o);
        if let Some(why) = why_not {
            diagnose::Job::add(&told, not_compared(&why));
        }
        if damage && !diagnose::Job::stopped(&told) {
            let o = DamageOptions { from, where_fn: Some(&out.where_fn), scrambled: out.scrambled, formats: vec![Box::new(M2ts::new())] };
            witty_disc_check::scan_damage(job, rest, fs.as_ref(), o);
        }
        out.scrambled
    })
}

/// `extends.diagnose`: an administrator picked a folder or an image.
pub(crate) async fn run_diagnose(cx: Cx, req: DiagnoseRequest) -> Result<DiagnoseReport, Problem> {
    let damage = module::chosen(&req, "damage", true);
    let mut o = DiscOptions { crawl: module::chosen(&req, "crawl", false), ..Default::default() };
    // The Java menus and libbluray's second opinion are the administrator's settings.
    let mut second = false;
    if let Ok(s) = cx.host_as_module().get_settings().await {
        let p = Prefs::from_settings(&s);
        (o.bdj, second) = (p.bdj, p.libbluray);
    }
    let d = Diagnose { want: DiscKind::Bluray, damage, engine: Some(engine(o, damage, second)), no_turn };
    module::diagnose(&cx, &LINE, &req, d).await
}
