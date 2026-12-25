// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `java_disc <folder> <application.jar> <class> [parameter]...`: writes a made-up disc, without picture or sound, whose
//! first play is this Java application, as `<folder>/BDMV`. For scripts/room-trial.py.

use witty_bluray::synth::{bdj_disc_files, bdjo};

fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [folder, jar, class, params @ ..] = a.as_slice() else {
        eprintln!("usage: java_disc <folder> <application.jar> <class> [parameter]...");
        std::process::exit(2);
    };
    let params: Vec<&str> = params.iter().map(String::as_str).collect();
    for (name, bytes) in bdj_disc_files(std::fs::read(jar)?, bdjo(class, &params)) {
        let to = std::path::Path::new(folder).join(name);
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(to, bytes)?;
    }
    Ok(())
}
