//! The scan hook: the host finds Blu-ray images and folders itself, and asks this module to describe
//! them. Describing is how a Blu-ray item gets its play address (DSC-026): the module sets the
//! item's play route to its own player, `/play/disc/wittybluray/{item}`, and says what is on the disc
//! when an administrator said so (DSC-024). It adds nothing else. The
//! route carries what an administrator saved in the disc's settings (`?mode=menu&fx=off`), and is set
//! again as soon as they save them.
//!
//! The host lets a module that only described an item set its route while no other module's route is
//! there. A refusal means someone else owns the link: it is left alone, not retried.

use std::future::Future;

use witty::Problem;
use witty::module::{Describe, Described};

use crate::engine_glue::KINDS;
use crate::sections::PLAY;
use witty_disc_routes::{CONTENT_FIELD, DiscSettings, play_query};

/// The libraries whose items can be disc images or folders, as witty.json's `scan.libraryKinds` lists them.
#[cfg(test)]
pub const LIBRARY_KINDS: [&str; 5] = ["movies", "shows", "anime", "videos", "discs"];

/// An item's play route: this module's player, with the query its saved settings make (empty for none).
pub fn play_route(item: &str, query: &str) -> String {
    match query {
        "" => format!("{PLAY}{item}"),
        q => format!("{PLAY}{item}?{q}"),
    }
}

/// Whether a described item is a Blu-ray: by its kind or this module's word for it, or, for a disc the server
/// named itself, the disc's format as its kind.
pub fn ours(d: &Describe) -> bool {
    let known = |k: &str| k == "bluray" || KINDS.contains(&k);
    known(&d.kind) || d.module_kind.as_deref().is_some_and(known)
}

/// Describes one item: a Blu-ray gets this module's play route, with the query its `saved` settings make
/// (asked only for a Blu-ray), and what an administrator said is on it. Anything else gets nothing.
pub async fn describe<Q, QR, F, R>(d: &Describe, saved: Q, set_route: F) -> Result<Described, Problem>
where
    Q: FnOnce(String) -> QR,
    QR: Future<Output = Result<DiscSettings, Problem>>,
    F: FnOnce(String, String) -> R,
    R: Future<Output = Result<(), Problem>>,
{
    if ours(d) && crate::store::valid_id(&d.item) {
        let own = saved(d.item.clone()).await?;
        set(set_route(d.item.clone(), play_route(&d.item, &play_query(&own))).await)?;
        if let Some(content) = own.content_words() {
            return Ok(Described { fields: [(CONTENT_FIELD.to_owned(), content.into())].into(), ..Default::default() });
        }
    }
    Ok(Described::default())
}

/// After an item's settings were saved: sets its play route again, through the same builder, and says what is on it.
pub async fn saved(cx: &witty::Cx, item: &str, own: &DiscSettings) -> Result<(), Problem> {
    let route = play_route(item, &play_query(own));
    set(cx.host_as_module().set_play_route(item, &witty::host::PlayRoute { route }).await)?;
    witty_disc_routes::say_content(cx, item, own).await
}

/// A refusal (4xx) means another module owns the item's link, which is theirs to keep: not an error.
fn set(r: Result<(), Problem>) -> Result<(), Problem> {
    match r {
        Err(p) if p.status >= 500 => Err(p),
        _ => Ok(()),
    }
}
