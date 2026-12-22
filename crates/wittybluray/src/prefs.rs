// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's settings (`settings.json`), as the disc sessions use them. The region, the age, the country, the
//! three languages (a person's own: `x-witty-scope: person`), whether a disc's Java menus run and which Java,
//! and whether a libbluray is asked for a second opinion.
//! Quality, maximum height, audio codec and the picture's shape are the host's transcoder's, and how a viewer
//! likes to start a disc is the app's, not the module's.

use serde::Deserialize;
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
    /// An administrator's own Java (a program, or a folder); empty is the one in the package.
    pub java_path: String,
    /// Cheaper picture handling.
    pub low_power: bool,
    /// Ask libbluray for a second opinion (`libbluray`).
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

/// The longest language code kept, in characters (`maxLength` of the three languages in `settings.json`).
pub const MAX_LANGUAGE: usize = 8;

/// The longest Java path kept, in characters (`maxLength` of `javaPath` in `settings.json`).
pub const MAX_JAVA_PATH: usize = 1024;

/// The settings as `settings.json` names them, before they are checked. A person's own map holds only the
/// languages.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Stored {
    region: String,
    age: i64,
    country: String,
    menu_language: Option<String>,
    audio_language: Option<String>,
    subtitle_language: Option<String>,
    bdj: bool,
    java_path: String,
    low_power: bool,
    libbluray: bool,
}

impl Stored {
    /// Reads one map of settings. The host checks them against `settings.json` before it gives them, so a map
    /// that still can't be read is said on the error output and taken as nothing set.
    fn read(m: &BTreeMap<String, Value>) -> Self {
        let v = Value::Object(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        serde_json::from_value(v).unwrap_or_else(|e| {
            eprintln!("wittybluray: the settings can't be read, so the defaults are used: {e}");
            Stored::default()
        })
    }

    /// The settings in range, with the default for what is not; a person's own languages beat the module's.
    fn validate(self, person: Stored) -> Prefs {
        let text = |s: &str, max: usize| s.trim().chars().take(max).collect::<String>();
        let language = |own: Option<String>, module: Option<String>| own.or(module).map(|s| text(&s, MAX_LANGUAGE)).unwrap_or_default();
        let country = self.country.trim();
        Prefs {
            region: region_register(&self.region),
            age: if (0..=254).contains(&self.age) { self.age } else { 0 },
            country: if country.len() == 2 && country.is_ascii() { country.to_uppercase() } else { String::new() },
            menu_language: language(person.menu_language, self.menu_language),
            audio_language: language(person.audio_language, self.audio_language),
            subtitle_language: language(person.subtitle_language, self.subtitle_language),
            bdj: self.bdj,
            java_path: text(&self.java_path, MAX_JAVA_PATH),
            low_power: self.low_power,
            libbluray: self.libbluray,
        }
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
        Stored::read(v).validate(Stored::read(person))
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
