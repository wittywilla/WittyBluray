#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The gate a release goes through before it may run a disc's Java: the box tests, with the Java in JAVA_HOME, have
# to really run here, try 133 ways out or more, and let none of them out, with both walls and with each by itself. Ignored, skipped or short is a failure.
# Where bdj/here.rs says this system isn't proven, a package never starts Java, so the result is only reported.
set -eu
cd "$(dirname "$0")/.."

case "$(uname -s)" in
  Linux) system='target_os = "linux"' ;;
  Darwin) system='target_os = "macos"' ;;
  MINGW* | MSYS* | CYGWIN*) system=windows ;;
  *) echo "box-gate: unknown system" >&2; exit 1 ;;
esac
proven="$(awk -v at="#[cfg($system)]" '$0 == at { getline; if ($0 ~ /^const PROVEN: bool = (true|false);/) { sub(/;.*/, ""); print $NF } }' crates/witty-bluray/src/bdj/here.rs)"
case "$proven" in true | false) ;; *) echo "box-gate: bdj/here.rs doesn't say whether this system is proven" >&2; exit 1 ;; esac

[ -n "${JAVA_HOME:-}" ] || { echo "box-gate: JAVA_HOME names no Java" >&2; exit 1; }
unset WMS_TEST_JAVA
out="$(WMS_REQUIRE_JAVA=1 cargo test --locked -p witty-bluray --lib tests::attack:: -- --nocapture --test-threads=1 2>&1)" && ran=0 || ran=$?
printf '%s\n' "$out"
probes="$(printf '%s\n' "$out" | grep -o "[0-9][0-9]* probes, 0 got out" | head -n 1 | cut -d" " -f1)"

if [ "$ran" = 0 ] && [ "${probes:-0}" -ge 133 ] && printf '%s\n' "$out" | grep -q 'test result: ok\. 3 passed; 0 failed; 0 ignored'; then
  echo "box-gate: passed, $probes probes, none got out"
elif [ "$proven" = false ]; then
  echo "box-gate: not passed here. This system is not proven, so packages for it never start Java."
else
  echo "box-gate: FAILED. No package that runs a disc's Java may be made for this system." >&2
  exit 1
fi
