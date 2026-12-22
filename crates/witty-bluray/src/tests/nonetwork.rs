// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::path::Path;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).expect("a folder").flatten() {
        let p = e.path();
        if p.is_dir() {
            // This folder's tests name the APIs they look for.
            if p.file_name().is_some_and(|n| n != "tests") {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The engine itself has no network code: WittyMediaPlayer's helper links it, and that helper
/// contains none. The module's service is what talks to the server.
#[test]
fn engine_has_no_network_code() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(!files.is_empty());
    let banned =
        ["std::net", "TcpStream", "TcpListener", "UdpSocket", "tokio::net", "reqwest", "hyper::", "rustls", "native_tls", "libloading::"];
    for f in files {
        let text = std::fs::read_to_string(&f).expect("a source file");
        for (i, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for b in banned {
                // The optional libbluray module loads a library, which is not network code, so
                // only the network names count.
                if b == "libloading::" {
                    continue;
                }
                assert!(!code.contains(b), "{}:{}: the engine uses {b}", f.display(), i + 1);
            }
        }
    }
    // And no dependency of the crate is a network library.
    let manifest = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).expect("the manifest");
    for dep in ["reqwest", "hyper", "ureq", "tokio", "rustls", "native-tls", "curl", "surf", "isahc"] {
        assert!(!manifest.lines().any(|l| l.trim_start().starts_with(dep)), "the engine depends on {dep}");
    }
}
