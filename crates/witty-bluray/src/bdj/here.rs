// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Whether a disc's Java menus are on by default on this computer. The owner's or the person's own setting goes
//! before it.

use std::sync::OnceLock;

use super::confine::{self, OuterBox, outer_box};

/// Whether `tests::attack::sandbox_holds` has passed on this system, with the outer box round Java. The one line to
/// change when it has.
#[cfg(target_os = "linux")]
const PROVEN: bool = true;
#[cfg(target_os = "macos")]
const PROVEN: bool = true;
#[cfg(windows)]
const PROVEN: bool = false;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
const PROVEN: bool = false;

/// The default for a disc's Java menus here, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Here {
    /// On unless someone turned them off, or off unless someone turned them on.
    pub on: bool,
    /// What decided it.
    pub why: Why,
}

/// Why Java menus are on or off by default.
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
    static IS: OnceLock<Here> = OnceLock::new();
    *IS.get_or_init(|| decide(PROVEN && !confine::hosted(), outer_box))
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
    }
}
