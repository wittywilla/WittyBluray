//! The scan hook: the host finds Blu-ray images and folders itself, and asks this module to describe
//! them. Describing is how a Blu-ray item gets its play address (DSC-026): the module sets the
//! item's play route to its own player, `/play/disc/wittybluray/{item}`, and adds nothing else. The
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

/// Describes one item: a Blu-ray gets this module's play route, with the query its saved settings make
/// (`query` is asked only for a Blu-ray), and anything else nothing.
pub async fn describe<Q, QR, F, R>(d: &Describe, query: Q, set_route: F) -> Result<Described, Problem>
where
    Q: FnOnce(String) -> QR,
    QR: Future<Output = Result<String, Problem>>,
    F: FnOnce(String, String) -> R,
    R: Future<Output = Result<(), Problem>>,
{
    if KINDS.contains(&d.kind.as_str()) && crate::store::valid_id(&d.item) {
        let q = query(d.item.clone()).await?;
        set(set_route(d.item.clone(), play_route(&d.item, &q)).await)?;
    }
    Ok(Described::default())
}

/// Sets an item's play route again after its settings were saved, through the same builder.
pub async fn route_again(cx: &witty::Cx, item: &str) -> Result<(), Problem> {
    let q = witty_disc_routes::disc_play_query(cx, item).await?;
    set(cx.host_as_module().set_play_route(item, &witty::host::PlayRoute { route: play_route(item, &q) }).await)
}

/// A refusal (4xx) means another module owns the item's link, which is theirs to keep: not an error.
fn set(r: Result<(), Problem>) -> Result<(), Problem> {
    match r {
        Err(p) if p.status >= 500 => Err(p),
        _ => Ok(()),
    }
}
