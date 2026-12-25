// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Says whether a test run has a Java to try (as `synth::test_java` finds it) or was told it must:
//! without either, the box test is listed as not run, never as passed.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(java_to_try)");
    let set = |k: &str| {
        println!("cargo::rerun-if-env-changed={k}");
        std::env::var_os(k).is_some_and(|v| !v.is_empty())
    };
    let named = [set("WMS_REQUIRE_JAVA"), set("WMS_TEST_JAVA"), set("JAVA_HOME")].contains(&true);
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "aarch64") { "arm64" } else { "x64" };
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let made = format!("../../bundled/{os}-{arch}/java/bin");
    println!("cargo::rerun-if-changed={made}");
    if named || std::path::Path::new(&made).is_dir() {
        println!("cargo::rustc-cfg=java_to_try");
    }
}
