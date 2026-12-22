// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A Blu-ray's sections on its page in every app (`screens.json`: `inserts` into the built-in `detail` page):
//! feature, scenes, episodes, other versions, bonus material, disc menus, why this playlist, diagnosis, and the
//! refusal of an encrypted disc. Each section is an SDUI source the host asks for with `uiSource`. A source
//! answers for Blu-rays only: for anything else, or a disc the person may not see, it answers nothing.

use crate::{
    engine_glue::{Engine, Want},
    host::Server,
    routes::{disc, is_bluray},
    sections::{self, Rows},
    store,
};
use serde_json::Value;
use witty::{
    Problem,
    module::{SourceAnswer, SourceRequest},
};
use witty_disc_routes::{DiscSettings, play_query, settings_key};

/// The source names, as `screens.json` has them (`wittybluray.<name>`).
pub const NAMES: [&str; 9] = [
    "wittybluray.refusal",
    "wittybluray.feature",
    "wittybluray.scenes",
    "wittybluray.episodes",
    "wittybluray.versions",
    "wittybluray.bonus",
    "wittybluray.menus",
    "wittybluray.why",
    "wittybluray.copy",
];

/// The sources that need the disc's page, not only its ranking.
fn wants_page(source: &str) -> bool {
    ["wittybluray.feature", "wittybluray.scenes", "wittybluray.bonus", "wittybluray.menus"].contains(&source)
}

/// The disc a source is about: its `item` parameter, as text.
pub fn item_param(req: &SourceRequest) -> Option<String> {
    match req.params.get("item") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// Answers one source for the person asking.
pub async fn answer<S: Server, E: Engine>(s: &S, e: &E, source: &str, req: &SourceRequest) -> Result<SourceAnswer, Problem> {
    let nothing = || Ok(SourceAnswer::default());
    let (Some(who), Some(id)) = (s.who().filter(|w| !w.id.is_empty()), item_param(req)) else { return nothing() };
    let item = match disc(s, &id).await {
        Ok(i) if is_bluray(&i) => i,
        // Another module's disc, or not this person's: no section.
        Err(p) if matches!(p.status, 400 | 403 | 404) => return nothing(),
        Err(p) => return Err(p),
        Ok(_) => return nothing(),
    };
    let choice = store::choice(s, &id).await?;
    let mut info = e.disc(&item, Want { page: wants_page(source) }).await?;
    if let Some(c) = &choice {
        info = info.with_main(c.ttn);
    }
    // An administrator's "Why this playlist" says whether libbluray can be asked to compare, or why not.
    if source == "wittybluray.why" && who.admin {
        info.second = crate::routes::second_state(e, info.scrambled).await;
    }
    let labels = store::labels(s, &id).await?;
    if let Some(p) = info.page.as_mut() {
        labels.apply(p);
    }
    // The disc's own play settings, kept by WittyDisc's disc-settings view.
    let settings: DiscSettings = s.stored(&settings_key(&id)).await?.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let disc_query = play_query(&settings);
    Ok(sections::answer(&Rows {
        source,
        item: &id,
        info: &info,
        labels: &labels,
        choice: choice.as_ref(),
        who,
        req,
        disc_query: &disc_query,
    }))
}
