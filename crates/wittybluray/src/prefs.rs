// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's settings (`settings.json`), as the disc sessions use them. The region, the age, the country, the
//! three languages (a person's own: `x-witty-scope: person`), whether a disc's Java menus run and which Java,
//! and whether a libbluray is asked for a second opinion.
//! Quality, maximum height, audio codec and the picture's shape are the host's transcoder's, and how a viewer
//! likes to start a disc is the app's, not the module's.

use serde_json::Value;
use std::collections::BTreeMap;
use witty::host::Settings;

/// What a session starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// The player's region as a Blu-ray register has it: 1 (A), 2 (B) or 4 (C).
    pub region: i64,
    /// The age discs that check it are told; 0 for no limit.
    pub age: i64,
    /// A two-letter country, upper case; empty for none.
    pub country: String,
    /// The language of menus.
    pub menu_language: String,
    /// The language of sound.
    pub audio_language: String,
    /// The language of subtitles.
    pub subtitle_language: String,
    /// Run a disc's Java menus.
    pub bdj: bool,
    /// The Java program, or a Java's folder; empty finds one.
    pub java_path: String,
    /// Cheaper picture handling.
    pub low_power: bool,
    /// Ask a libbluray the owner installed for a second opinion (`blurayLibbluray`).
    pub libbluray: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            region: 1,
            age: 0,
            country: String::new(),
            menu_language: String::new(),
            audio_language: String::new(),
            subtitle_language: String::new(),
            bdj: false,
            java_path: String::new(),
            low_power: false,
            libbluray: false,
        }
    }
}

/// The register value of a region letter: A is 1, B is 2, C is 4.
pub fn region_register(letter: &str) -> i64 {
    match letter.trim().to_ascii_uppercase().as_str() {
        "B" => 2,
        "C" => 4,
        _ => 1,
    }
}

impl Prefs {
    /// Reads the settings the host gives, keeping what is in range and the default for the rest. A person's own
    /// choices (the languages) come from `person`, else from the module's values.
    pub fn from_settings(s: &Settings) -> Self {
        Self::from_values(&s.values, &s.person)
    }

    /// As [`Prefs::from_settings`], from the two maps.
    pub fn from_values(v: &BTreeMap<String, Value>, person: &BTreeMap<String, Value>) -> Self {
        let text = |k: &str, max: usize| {
            person.get(k).or_else(|| v.get(k)).and_then(Value::as_str).map(|s| s.trim().chars().take(max).collect::<String>())
        };
        let country = v.get("country").and_then(Value::as_str).map(str::trim).filter(|c| c.len() == 2 && c.is_ascii());
        Self {
            region: v.get("region").and_then(Value::as_str).map_or(1, region_register),
            age: v.get("age").and_then(Value::as_i64).filter(|n| (0..=254).contains(n)).unwrap_or(0),
            country: country.map_or_else(String::new, str::to_uppercase),
            menu_language: text("menuLanguage", 12).unwrap_or_default(),
            audio_language: text("audioLanguage", 12).unwrap_or_default(),
            subtitle_language: text("subtitleLanguage", 12).unwrap_or_default(),
            bdj: v.get("bdjEnabled").and_then(Value::as_bool).unwrap_or(false),
            java_path: v.get("javaPath").and_then(Value::as_str).map(|s| s.trim().chars().take(1024).collect()).unwrap_or_default(),
            low_power: v.get("lowPower").and_then(Value::as_bool).unwrap_or(false),
            libbluray: v.get("blurayLibbluray").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    /// As a session's preferences.
    pub fn session(&self) -> witty_disc_session::Prefs {
        witty_disc_session::Prefs {
            menu_language: self.menu_language.clone(),
            audio_language: self.audio_language.clone(),
            subtitle_language: self.subtitle_language.clone(),
            low_power: self.low_power,
            wide: true,
            bluray_region: self.region,
            bluray_age: self.age,
            country: self.country.clone(),
            bdj: self.bdj,
            ..Default::default()
        }
    }
}
