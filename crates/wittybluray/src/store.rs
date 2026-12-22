// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the module keeps, in the host's store (capability `store`), as the module itself: an administrator's
//! names for a disc's playlists and chapters (`disc.<item>.names`, shared with WittyDisc's disc-names view and
//! the player's chapter names), the film an administrator chose
//! (`choice/<item>`), and each disc's ranking (`rank/<item>`), so it isn't worked out again until the disc or
//! the engine changes.

use crate::{
    host::Server,
    model::{Choice, Labels, Rank},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use witty::Problem;
use witty_disc_routes::{names_key, settings_key};

/// Where an administrator's choice of film is kept.
pub const CHOICE: &str = "choice/";

/// Where a disc's ranking is kept.
pub const RANK: &str = "rank/";

/// An item's id, as far as it may be part of a key: letters, digits, `-` and `_`, at most 64.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What is kept under a key, read as `T`. A value that can't be read is said on the error output, which the host
/// keeps in the module's log, and is taken as nothing: it is written again the next time it changes.
async fn read<S: Server, T: DeserializeOwned>(s: &S, key: &str) -> Result<Option<T>, Problem> {
    Ok(s.stored(key).await?.and_then(|v| match serde_json::from_value(v) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("wittybluray: what is kept under {key} can't be read, so it is left out: {e}");
            None
        }
    }))
}

/// A disc's names (never missing: a disc with none has empty maps).
pub async fn labels<S: Server>(s: &S, item: &str) -> Result<Labels, Problem> {
    Ok(read::<_, Labels>(s, &names_key(item)).await?.unwrap_or_default().clean())
}

/// Replaces a disc's names with the cleaned ones; with none left the disc is forgotten.
pub async fn set_labels<S: Server>(s: &S, item: &str, l: &Labels) -> Result<Labels, Problem> {
    let l = l.clean();
    let key = names_key(item);
    if l == Labels::default() {
        s.forget(&key).await?;
    } else {
        s.store(&key, json!({"titles": l.titles, "chapters": l.chapters})).await?;
    }
    Ok(l)
}

/// The film an administrator chose for a disc, if one did.
pub async fn choice<S: Server>(s: &S, item: &str) -> Result<Option<Choice>, Problem> {
    read(s, &format!("{CHOICE}{item}")).await
}

/// Makes a title the disc's film.
pub async fn set_choice<S: Server>(s: &S, item: &str, c: &Choice) -> Result<(), Problem> {
    s.store(&format!("{CHOICE}{item}"), serde_json::to_value(c).unwrap_or(Value::Null)).await
}

/// Forgets the choice: the engine's pick is the film again.
pub async fn clear_choice<S: Server>(s: &S, item: &str) -> Result<(), Problem> {
    s.forget(&format!("{CHOICE}{item}")).await
}

/// A disc's ranking as kept: with the engine that gave it and the disc it was worked out for, so that it is
/// believed only while both are the same.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    /// The engine that gave the ranking (`wittybluray 0.10.0`).
    pub engine: String,
    /// A digest of what the disc was made of when it was ranked.
    pub disc: String,
    /// The volume's name, or the item's title.
    #[serde(default)]
    pub label: String,
    /// How long the engine's pick plays.
    #[serde(default)]
    pub runtime_sec: f64,
    /// The ranking.
    pub rank: Rank,
}

/// The ranking kept for a disc, if there is one that is this engine's and this disc's.
pub async fn kept<S: Server>(s: &S, item: &str, engine: &str, disc: &str) -> Result<Option<Kept>, Problem> {
    let k: Option<Kept> = read(s, &format!("{RANK}{item}")).await?;
    Ok(k.filter(|k| k.engine == engine && k.disc == disc && k.rank.engine == engine))
}

/// Keeps a disc's ranking.
pub async fn keep<S: Server>(s: &S, item: &str, k: &Kept) -> Result<(), Problem> {
    s.store(&format!("{RANK}{item}"), serde_json::to_value(k).unwrap_or(Value::Null)).await
}

/// Forgets a disc's ranking, so it is worked out again.
pub async fn forget_rank<S: Server>(s: &S, item: &str) -> Result<(), Problem> {
    s.forget(&format!("{RANK}{item}")).await
}

/// Drops everything kept about a disc, when its item is gone.
pub async fn forget_item<S: Server>(s: &S, item: &str) -> Result<(), Problem> {
    s.forget(&names_key(item)).await?;
    s.forget(&settings_key(item)).await?;
    s.forget(&format!("{CHOICE}{item}")).await?;
    forget_rank(s, item).await
}

/// Drops everything the module keeps, when it is removed and its data is not kept.
pub async fn forget_all<S: Server>(s: &S) -> Result<(), Problem> {
    // `disc.<item>.names` and `disc.<item>.settings`, kept as WittyDisc's views keep them.
    for prefix in ["disc.", CHOICE, RANK] {
        for key in s.keys(prefix).await? {
            s.forget(&key).await?;
        }
    }
    Ok(())
}
