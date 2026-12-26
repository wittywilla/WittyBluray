// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Whether a disc's Java may run on this computer at all: only inside the system's own box, whole and proven
//! here. No setting, person or program goes before it; a setting can only turn Java menus off.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::confine::{self, OuterBox, outer_box};

/// Whether `tests::attack::sandbox_holds` has passed on this system, with the outer box round Java. The one line to
/// change when it has.
#[cfg(target_os = "linux")]
const PROVEN: bool = true;
// Apple silicon only: what held there says nothing about an Intel Mac, which hasn't been tried.
#[cfg(target_os = "macos")]
const PROVEN: bool = cfg!(target_arch = "aarch64");
#[cfg(windows)]
const PROVEN: bool = false;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
const PROVEN: bool = false;

/// The same for Java in a room of the server's (`room`): whether the hostile disc was held on this system, through a
/// real server, in the room and by each wall alone (scripts/room-trial.py), and Java that took too much processor time or too
/// many threads was ended by the server. The manifest names both limits (`rooms.bdj`), and a server that doesn't know them
/// refuses the manifest.
const PROVEN_IN_ROOM: bool = cfg!(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")));

/// The default for a disc's Java menus here, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Here {
    /// May run, unless someone turned them off. When false, Java never starts.
    pub on: bool,
    /// What decided it.
    pub why: Why,
}

/// What a person is told where Java can't run.
pub const CANT_RUN: &str = "This disc's own menus can't run safely on this computer. The movie plays without them.";

/// Why Java menus may or may not run.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The hostile disc was held on this system, and the system's own box is round Java: on.
    Proven,
    /// The hostile disc hasn't been tried on this system, or this program is in somebody else's box, where Java
    /// gets none of its own.
    NotProvenHere,
    /// This computer can't close everything to Java's process (files, network, other programs), as an older Linux
    /// can't: only Java's own box would hold a disc's program there.
    NoSecondWall,
}

/// The default for this computer. Quick, and no Java starts: the system's box is tried once, and the answer kept.
pub fn here() -> Here {
    if ROOMS.load(Ordering::SeqCst) {
        return here_in_room();
    }
    static IS: OnceLock<Here> = OnceLock::new();
    *IS.get_or_init(|| decide(PROVEN && !confine::hosted(), outer_box))
}

/// Asked where Java is started. The crate's own tests also try the box on a system still to be proven, which is
/// how one gets proven; they need it whole all the same.
pub(super) fn may_start() -> bool {
    decide((PROVEN || cfg!(test)) && !confine::hosted(), outer_box).on
}

/// Whether this program has its server start Java.
static ROOMS: AtomicBool = AtomicBool::new(false);

/// Says that this program never starts Java itself and has its server start it in a room: [`here`] then answers for that.
pub fn java_runs_in_rooms() {
    ROOMS.store(true, Ordering::SeqCst);
}

/// [`here`] for a program that has its server start Java, as the module does. Whether this computer can close a room is
/// the server's to say, and is asked at each start: this says only whether it is asked at all.
pub fn here_in_room() -> Here {
    let on = may_start_in_room();
    Here { on, why: if on { Why::Proven } else { Why::NotProvenHere } }
}

/// Asked where a room is asked for. A build for the run that proves a system (the feature `trial`) tries it before.
pub(super) fn may_start_in_room() -> bool {
    PROVEN_IN_ROOM || cfg!(feature = "trial")
}

fn decide(proven: bool, outer: impl FnOnce() -> OuterBox) -> Here {
    let why = match () {
        () if !proven => Why::NotProvenHere,
        () if !outer().whole() => Why::NoSecondWall,
        () => Why::Proven,
    };
    Here { on: why == Why::Proven, why }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_proven_system_with_a_whole_second_wall_is_on() {
        let whole = OuterBox { files: true, network: true, programs: true, others: true };
        assert_eq!(decide(true, || whole), Here { on: true, why: Why::Proven });
        // Namespaces alone close the network, and leave the files open.
        for part in [
            OuterBox { files: false, ..whole },
            OuterBox { network: false, ..whole },
            OuterBox { programs: false, ..whole },
            OuterBox { others: false, ..whole },
            OuterBox { network: true, ..OuterBox::default() },
        ] {
            assert_eq!(decide(true, || part), Here { on: false, why: Why::NoSecondWall }, "{part:?}");
        }
        assert_eq!(decide(false, || unreachable!("nothing is tried")), Here { on: false, why: Why::NotProvenHere });
        assert_eq!(here(), here());
        assert!(!here().on || outer_box().whole());
        assert!(!may_start() || outer_box().whole(), "no box, no Java");
    }
}
