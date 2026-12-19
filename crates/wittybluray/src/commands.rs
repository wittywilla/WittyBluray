// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The page's commands (`wittybluray:<name>` in screens.json), run through the module's uiCommand. Each answers
//! with an SDUI Answer: `{"refresh": true}` when it's done, a field's message in `errors` when what was asked
//! can't be done, and a Problem only for a failure (not an administrator, no such disc).

use serde_json::{Value, json};
use witty::Problem;
use witty::module::{CommandAnswer, CommandRequest};

use crate::engine_glue::Engine;
use crate::host::Server;
use crate::routes::{self, ChooseBody, RankBody};

/// The commands, as the host calls them (screens.json's ops without `wittybluray:`).
pub const NAMES: [&str; 4] = ["choose", "clearChoice", "rank", "compare"];

fn answer(v: Value) -> CommandAnswer {
    serde_json::from_value(v).unwrap_or_default()
}

/// Nothing more to say: the page reads its sections again.
pub fn done() -> CommandAnswer {
    answer(json!({"refresh": true}))
}

/// The playlist the person picked: a number, or a number as text.
fn ttn(req: &CommandRequest) -> Option<u32> {
    match req.params.get("ttn") {
        Some(Value::Number(n)) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Runs one command for the person asking.
pub async fn run<S: Server, E: Engine>(s: &S, e: &E, name: &str, req: &CommandRequest) -> Result<CommandAnswer, Problem> {
    let id = req.item.as_deref().filter(|i| !i.is_empty()).ok_or_else(|| Problem::missing("item"))?;
    match name {
        "choose" => {
            let Some(t) = ttn(req) else {
                return Ok(answer(json!({"errors": {"ttn": "Say which playlist."}})));
            };
            match routes::do_choose(s, e, id, ChooseBody { ttn: Some(t) }).await {
                // What the disc can't do is the field's message; the form stays open.
                Err(p) if p.code == "WM3002" => Ok(answer(json!({"errors": {"ttn": p.detail}}))),
                r => r.map(|_| done()),
            }
        }
        "clearChoice" => routes::do_clear_choice(s, e, id).await.map(|_| done()),
        "rank" | "compare" => routes::do_rank(s, e, id, RankBody { second_opinion: name == "compare" }).await.map(|_| done()),
        _ => Err(Problem::new(404, "WM4001", "No such command", format!("wittybluray has no command {name}"))),
    }
}
