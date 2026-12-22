// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's `libbluray` process. The server starts it when an administrator asks for a comparison, and
//! stops it when it has been idle a while. The main process has checked by then that the disc isn't encrypted,
//! and has put a copy of its navigation files in `data/libbluray/<session>/BDMV`: this process never sees the
//! disc.
//!
//! With a folder as its argument it answers once, for that folder, on standard output:
//! `wittybluray rank <disc> --libbluray <this program>` asks it so.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use witty::{Cx, Message, Problem, Socket};
use witty_bluray::libbluray::link::{self, Ask, FOLDER, LINK_OPERATION, Said};
use witty_bluray::libbluray::{capability, read_folder};
use wittybluray_libbluray::Bundled;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if let Some(folder) = std::env::args_os().nth(1) {
        println!("{}", link::fit(read(Path::new(&folder))));
        return ExitCode::SUCCESS;
    }
    witty::Module::new().socket(LINK_OPERATION, answer).run().await
}

/// One link: each question gets one answer.
async fn answer(_: Cx, mut s: Socket) -> Result<(), Problem> {
    while let Some(m) = s.recv().await {
        let said = match m {
            Message::Text(t) => match serde_json::from_str::<Ask>(&t) {
                Ok(q) => answer_one(q).await,
                Err(e) => Said::failed(format!("not a question this process knows: {e}")),
            },
            Message::Binary(_) => Said::failed("not a question this process knows"),
        };
        s.send(link::fit(said)).await?;
    }
    Ok(())
}

async fn answer_one(q: Ask) -> Said {
    match q {
        Ask::Capability => Said::Cap(capability(&Bundled)),
        Ask::Read { dir } => {
            let Some(data) = witty::data().filter(|_| link::valid_name(&dir)) else {
                return Said::failed("no such disc folder");
            };
            let path: PathBuf = data.join(FOLDER).join(dir);
            match tokio::task::spawn_blocking(move || read(&path)).await {
                Ok(said) => said,
                Err(e) => Said::failed(format!("libbluray stopped: {e}")),
            }
        }
    }
}

fn read(folder: &Path) -> Said {
    match read_folder(&Bundled, folder) {
        Ok(info) => Said::Info(info),
        Err(e) => Said::failed(e.to_string()),
    }
}
