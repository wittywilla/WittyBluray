// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyBluray, a module for WittyMediaServer (module API 7): Blu-ray images with their menus, including 4K, HDR
//! and 3D discs. The module owns a disc's page and its analysis, which playlist is the film (and an
//! administrator's choice of another), the names given to playlists and chapters, and, through
//! `witty-disc-routes`, the disc sessions. Video goes out through the host's `transcode`.

mod check;
mod cli;
mod commands;
mod disckey;
mod engine_glue;
mod host;
mod java_link;
mod libbluray_link;
mod model;
mod prefs;
mod reader;
mod rooms;
mod routes;
mod scan;
mod sections;
mod sources;
mod store;
#[cfg(test)]
mod tests;

use host::CxServer;
use witty::{
    Cx, Problem, events,
    module::{Event, Uninstall},
};

/// A disc's item went: what was kept about it goes too.
async fn item_removed(cx: Cx, event: Event) -> Result<(), Problem> {
    let item = event.data.get("item").and_then(|v| v.as_str()).unwrap_or_default();
    if store::valid_id(item) {
        store::forget_item(&CxServer(&cx), item).await?;
    }
    Ok(())
}

/// Someone started or stopped playing: a disc check rests while anyone plays.
async fn activity(_: Cx, event: Event) -> Result<(), Problem> {
    check::playing(&check::LINE, &event.data);
    Ok(())
}

/// The module is removed: its names, choices and rankings go unless the administrator keeps the data.
async fn uninstall(cx: Cx, u: Uninstall) -> Result<(), Problem> {
    if u.remove_data { store::forget_all(&CxServer(&cx)).await } else { Ok(()) }
}

// The runtime only waits on the host and the other processes: reading a disc runs on blocking threads, so one
// runtime thread never holds work up, and with nothing to do it sleeps (the idle check counts its wakeups).
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    // scripts/check-package.py looks for these words, and refuses a package that has them.
    #[cfg(feature = "trial")]
    eprintln!("wittybluray: a trial build for scripts/room-trial.py, never to be used");
    // With a command of its own the program is a tool for a person; with none, it is the module a host started.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = args.first().filter(|a| cli::is_command(a)) {
        return cli::run(cmd, &args[1..]);
    }
    // The manifest's second process runs a disc's Java programs, and nothing else.
    if std::env::var(witty::env::PROCESS).is_ok_and(|p| p == "bdj") {
        return java_link::run_bdj().await;
    }
    let mut module = witty::Module::new()
        .start(|cx| async move {
            java_link::remember_host(&cx);
            // Whether anyone is playing now; `activity.changed` says when that changes.
            if let Ok(a) = cx.host().get_activity().await {
                check::LINE.set_busy(a.playing > 0);
            }
            // The program files and navigation files of sessions a process that ended left behind.
            if let Some(d) = witty::data() {
                let _ = tokio::fs::remove_dir_all(d.join("bdj").join("sessions")).await;
                libbluray_link::clean(&d).await;
            }
            Ok(())
        })
        .routes(routes::router())
        .event(events::LIBRARY_ITEM_REMOVED, item_removed)
        .event(events::ACTIVITY_CHANGED, activity)
        .event(events::USER_LIMITS_CHANGED, engine_glue::limits_changed)
        .uninstall(uninstall)
        .check("disc", check::run_library_check)
        .diagnose(check::run_diagnose)
        .describe(|cx, d| async move {
            let host = cx.host_as_module().clone();
            let q = &cx;
            scan::describe(
                &d,
                |item| async move { witty_disc_routes::disc_settings(q, &item).await },
                |item, route| async move { host.set_play_route(&item, &witty::host::PlayRoute { route }).await },
            )
            .await
        });
    for name in sources::NAMES {
        // The server strips the module's own name before it calls a source.
        let short = name.strip_prefix("wittybluray.").unwrap_or(name);
        module =
            module.source(short, move |cx, req| async move { sources::answer(&CxServer(&cx), &engine_glue::Real(&cx), name, &req).await });
    }
    for name in commands::NAMES {
        module =
            module.command(name, move |cx, req| async move { commands::run(&CxServer(&cx), &engine_glue::Real(&cx), name, &req).await });
    }
    // The shared feature disc.playback.bluray: another module (TV channels, previews) plays a disc's titles without its menus.
    module = witty_disc_routes::playback::playback(module, &engine_glue::disc_config(), witty_disc_routes::playback::BLURAY);
    module.run().await
}
