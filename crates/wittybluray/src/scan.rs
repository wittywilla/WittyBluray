//! The scan hook: the host finds Blu-ray images and folders itself, and asks this module to describe
//! them. Describing is how a Blu-ray item gets its play address (DSC-026): the module sets the
//! item's play route to its own player, `/play/disc/wittybluray/{item}`, and adds nothing else.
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

/// Describes one item: a Blu-ray gets this module's play route, anything else nothing.
pub async fn describe<F, R>(d: &Describe, set_route: F) -> Result<Described, Problem>
where
    F: FnOnce(String, String) -> R,
    R: Future<Output = Result<(), Problem>>,
{
    if KINDS.contains(&d.kind.as_str()) && crate::store::valid_id(&d.item) {
        match set_route(d.item.clone(), format!("{PLAY}{}", d.item)).await {
            // A refusal (4xx): another module owns the item's link, which is theirs to keep.
            Err(p) if p.status >= 500 => return Err(p),
            _ => {}
        }
    }
    Ok(Described::default())
}
