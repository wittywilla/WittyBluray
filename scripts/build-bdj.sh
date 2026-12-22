#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# witty runs this to build the `bdj` process (`build.bdj` in witty.json). That process starts Java, so this makes the
# Java runtime of the platform first, in bundled/<platform>/java, where witty then finds the program java/bin/java
# and packs the whole folder. The process is the module's own program, built as witty builds it for `main`.
# witty says WITTY_OS, WITTY_ARCH and WITTY_OUT.
set -eu
cd "$(dirname "$0")/.."
sh scripts/java-runtime.sh "$WITTY_OS" "$WITTY_ARCH" "bundled/$WITTY_OS-$WITTY_ARCH/java"

case "$WITTY_ARCH" in x64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) echo "no $WITTY_ARCH build" >&2; exit 1 ;; esac
case "$WITTY_OS" in
  linux) target="$arch-unknown-linux-musl" ;;
  macos) target="$arch-apple-darwin" ;;
  windows)
    target="$arch-pc-windows-msvc"
    # The C runtime goes into the program, as in every Windows program witty builds.
    if [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
      CARGO_ENCODED_RUSTFLAGS="$(printf '%s\037-C\037target-feature=+crt-static' "$CARGO_ENCODED_RUSTFLAGS")"
      export CARGO_ENCODED_RUSTFLAGS
    else
      RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=+crt-static"
      export RUSTFLAGS
    fi ;;
  *) echo "no $WITTY_OS build" >&2; exit 1 ;;
esac
# cargo says where it put the program, whatever target folder is set.
made="$(cargo build --release --bin wittybluray --target "$target" --message-format=json-render-diagnostics |
  sed -n 's/.*"executable":"\([^"]*wittybluray\(\.exe\)\{0,1\}\)".*/\1/p' | tail -n 1 | sed 's/\\\\/\//g')"
[ -n "$made" ] || { echo "cargo made no wittybluray" >&2; exit 1; }
cp "$made" "$WITTY_OUT"
