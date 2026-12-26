// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
//! Answers `uname` for the Java that runs a disc's menus, where the system lets it have no name of its own: Linux, a
//! common version, and no word of this computer. The call itself is refused there (`bdj/confine.rs`).
#![no_std]

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

const EACH: usize = 65;
#[cfg(target_arch = "x86_64")]
const MACHINE: &[u8] = b"x86_64";
#[cfg(target_arch = "aarch64")]
const MACHINE: &[u8] = b"aarch64";
/// What `struct utsname` holds, in its order, as `enter` in `bdj/confine.rs` names a computer elsewhere.
const SAYS: [&[u8]; 6] = [b"Linux", b"localhost", b"5.15.0", b"#1", MACHINE, b"(none)"];

/// # Safety
/// `to` is a `struct utsname`, as for the call this takes the place of.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn uname(to: *mut u8) -> i32 {
    let mut at = 0;
    while at < SAYS.len() * EACH {
        let byte = SAYS[at / EACH].get(at % EACH).copied().unwrap_or(0);
        // SAFETY: the structure is six texts of this length. Volatile, so that no library call is made of it.
        unsafe { to.add(at).write_volatile(byte) };
        at += 1;
    }
    0
}
