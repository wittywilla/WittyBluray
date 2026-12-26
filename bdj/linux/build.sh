#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds uname-x86_64.so and uname-aarch64.so from uname.rs, on any system, with the toolchain rust-toolchain.toml names
# (rustup target add x86_64-linux-android aarch64-linux-android). They use no library, so any Linux takes them.
set -eu
cd "$(dirname "$0")"
for a in x86_64 aarch64; do
  rustc --edition 2024 --crate-type cdylib --crate-name uname --target "$a-linux-android" -C linker=rust-lld -C linker-flavor=ld.lld \
    -C panic=abort -C opt-level=2 -C strip=symbols -C default-linker-libraries=no \
    -C link-arg=-nostdlib -C link-arg=-zmax-page-size=65536 -C link-arg=-znoexecstack -C link-arg=--build-id=none \
    -o "uname-$a.so" uname.rs
done
