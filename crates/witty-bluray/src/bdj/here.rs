// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Whether a disc's Java may run on this computer at all: only inside the system's own box, whole and proven
//! here. No setting, person or program goes before it; a setting can only turn Java menus off.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::confine::{self, OuterBox, outer_box};

/// The one list of where a disc's Java is proven, as system and processor: the hostile disc and every break-out
/// attempt were held there, inside the system's own box and through a real server's room (scripts/room-trial.py).
/// Anything not listed is off, without anybody having to think of it. A pair is added only with its record, in
/// `SANDBOX-RUNS.md`.
const PROVEN: &[(&str, &str)] = &[
    // SANDBOX-RUNS.md: "Through the server", Fedora, x64 (b3f7734).
    ("linux", "x86_64"),
    // SANDBOX-RUNS.md: "Through the server", macOS 27.2.1, Apple silicon (b3f7734, ed8153e5).
    ("macos", "aarch64"),
];

/// Whether this pair is on the list.
fn listed(os: &str, arch: &str) -> bool {
    PROVEN.contains(&(os, arch))
}

/// Whether this program was built for a pair on the list.
fn proven() -> bool {
    listed(std::env::consts::OS, std::env::consts::ARCH)
}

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
    *IS.get_or_init(|| decide(proven() && !confine::hosted(), outer_box))
}

/// Asked where Java is started. The crate's own tests also try the box on a system still to be proven, which is
/// how one gets proven; they need it whole all the same.
pub(super) fn may_start() -> bool {
    decide((proven() || cfg!(test)) && !confine::hosted(), outer_box).on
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
    proven() || cfg!(feature = "trial")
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
    fn a_pair_that_is_not_listed_never_starts_java() {
        let whole = OuterBox { files: true, network: true, programs: true, others: true };
        for os in ["linux", "macos", "windows", "freebsd", "ios", "android", ""] {
            for arch in ["x86_64", "aarch64", "arm", "x86", "riscv64", ""] {
                let on = decide(listed(os, arch), || whole).on;
                let want = matches!((os, arch), ("linux", "x86_64") | ("macos", "aarch64"));
                assert_eq!(on, want, "{os} {arch}");
            }
        }
    }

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
