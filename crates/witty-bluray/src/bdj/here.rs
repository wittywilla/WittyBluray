// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Whether a disc's Java menus are on by default on this computer. The owner's or the person's own setting goes
//! before it.

use std::sync::OnceLock;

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
    /// The hostile disc hasn't been tried on this system.
    NotProvenHere,
    /// This computer has no box of its own to put Java in: only Java's own would hold a disc's program.
    NoSecondWall,
}

/// The default for this computer. Quick, and no Java starts: the system's box is tried once, and the answer kept.
pub fn here() -> Here {
    static IS: OnceLock<Here> = OnceLock::new();
    *IS.get_or_init(|| decide(PROVEN, second_wall))
}

fn decide(proven: bool, second_wall: impl FnOnce() -> bool) -> Here {
    let why = match () {
        () if !proven => Why::NotProvenHere,
        () if !second_wall() => Why::NoSecondWall,
        () => Why::Proven,
    };
    Here { on: why == Why::Proven, why }
}

/// On Linux either will do: namespaces are refused inside the server's own box round a module, where Landlock and
/// the system call filter still hold.
fn second_wall() -> bool {
    #[cfg(target_os = "linux")]
    if super::confine::linux::namespaces() {
        return true;
    }
    super::outer_box().whole()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_proven_system_with_a_second_wall_is_on() {
        assert_eq!(decide(true, || true), Here { on: true, why: Why::Proven });
        assert_eq!(decide(true, || false), Here { on: false, why: Why::NoSecondWall });
        assert_eq!(decide(false, || unreachable!("nothing is tried")), Here { on: false, why: Why::NotProvenHere });
        assert_eq!(here(), here());
    }
}
