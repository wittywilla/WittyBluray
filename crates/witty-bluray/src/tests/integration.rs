// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::path::Path;

/// integration.json is what a server reads strictly at install. WittyModule's own check
/// (`ParseIntegration` and `Validate`) and the commands of `UI()` belong to the module crate; the
/// part that is the engine's own is checked here: the file reads, names this module, and every
/// operation it lists is routed to an HTTP route it declares.
#[test]
fn integration_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("module.json")).expect("module.json")).expect("module.json parses");
    let b = std::fs::read(root.join("integration.json")).expect("integration.json");
    let int: serde_json::Value = serde_json::from_slice(&b).expect("integration.json parses");
    assert_eq!(int["format"], "wittymodule-integration");
    assert_eq!(int["formatVersion"], 1);
    assert_eq!(int["module"], manifest["id"].clone(), "it names another module");
    let routes: Vec<String> = int["http"]
        .as_array()
        .expect("http routes")
        .iter()
        .flat_map(|r| {
            r["methods"]
                .as_array()
                .expect("methods")
                .iter()
                .map(move |m| format!("{} {}", m.as_str().unwrap_or(""), r["path"].as_str().unwrap_or("")))
        })
        .collect();
    for op in int["sdui"]["ops"].as_array().expect("ops") {
        let http = op["http"].as_str().expect("an op's route");
        assert!(routes.iter().any(|r| r == http), "{} routes to {http}, which is not declared", op["id"]);
    }
}
