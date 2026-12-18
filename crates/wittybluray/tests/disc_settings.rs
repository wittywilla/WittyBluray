// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's settings on the SDK's test host, with this module's own program and manifest: saving them in
//! the dialog sets the item's play route again at once, through the same builder the scan uses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use serde_json::{Value, json};
use witty::host::GetItemParams;
use witty::module::Person;
use witty_bluray::synth;
use witty_host::{Options, WittyHost, people};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Opens (no body) or saves a disc's settings as the dialog does; a process only just started may be
/// unreachable for a moment (WM3005).
async fn dialog(h: &WittyHost, who: &Person, item: &str, body: Option<Value>) -> (u16, String) {
    for tries in 0..6 {
        let r = Request::builder()
            .method(if body.is_some() { "PUT" } else { "GET" })
            .uri(format!("/views/disc-settings/{item}"))
            .header("content-type", "application/json")
            .body(body.as_ref().map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        match h.request(Some(who), r).await {
            Err(p) if p.code == "WM3005" && tries < 5 => tokio::time::sleep(Duration::from_millis(200 * (tries + 1))).await,
            Err(p) => return (p.status, format!("{} {}", p.code, p.detail)),
            Ok(a) => {
                let status = a.status().as_u16();
                return (status, String::from_utf8_lossy(&to_bytes(a.into_body(), usize::MAX).await.unwrap()).into_owned());
            }
        }
    }
    unreachable!()
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_a_discs_settings_sets_its_play_route_again() {
    let c = witty_manifest::check(&root(), None);
    assert!(c.found.is_empty(), "{}", c.found.iter().map(ToString::to_string).collect::<String>());
    let exe = env!("CARGO_BIN_EXE_wittybluray").to_owned();
    let commands = BTreeMap::from([("main".to_owned(), vec![exe.clone()]), ("bdj".to_owned(), vec![exe])]);
    let jar = std::fs::read(root().join("bdj/testdata/00000.jar")).expect("the test application");
    let files: Vec<(String, Vec<u8>)> = synth::bdj_disc_files(jar, synth::bdjo("t.TestXlet", &["hello world"])).into_iter().collect();
    let o = Options::new(&root(), c.manifest.unwrap(), c.routes, commands)
        .item_files("bd-1", "films", "bluray-folder", "A disc", files)
        .described(&["bd-1"]);
    let h = WittyHost::start(o).unwrap();
    let admin = people().into_iter().find(|p| p.admin).expect("an administrator");
    let route = async || h.client(None).get_item("bd-1", &GetItemParams::default()).await.unwrap().play_route;

    // The administrator opens the dialog, then saves.
    let (status, b) = dialog(&h, &admin, "bd-1", None).await;
    assert_eq!(status, 200, "{b}");
    let (status, b) = dialog(&h, &admin, "bd-1", Some(json!({"content": "", "playMode": "title", "insertFx": "off"}))).await;
    assert_eq!(status, 200, "{b}");
    assert_eq!(route().await.as_deref(), Some("/play/disc/wittybluray/bd-1?mode=title&fx=off"));
    // Back to the server's defaults: the plain route.
    let (status, b) = dialog(&h, &admin, "bd-1", Some(json!({"content": "", "playMode": "", "insertFx": ""}))).await;
    assert_eq!(status, 200, "{b}");
    assert_eq!(route().await.as_deref(), Some("/play/disc/wittybluray/bd-1"));
    h.stop().await;
}
