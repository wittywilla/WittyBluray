#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# The gate a release goes through before it may run a disc's Java: the box tests, with the Java in JAVA_HOME, have
# to really run here, try 133 ways out or more, and let none of them out, with both walls and with each by itself. Ignored, skipped or short is a failure.
# Where bdj/here.rs says this system isn't proven, a package never starts Java, so the result is only reported.
set -eu
cd "$(dirname "$0")/.."

# The system and processor the module is built for here, as bdj/here.rs writes a proven pair.
case "$(uname -s)" in
  Linux) system=linux ;;
  Darwin) system=macos ;;
  MINGW* | MSYS* | CYGWIN*) system=windows ;;
  *) echo "box-gate: unknown system" >&2; exit 1 ;;
esac
arch="$(rustc -vV | sed -n 's/^host: \([^-]*\)-.*/\1/p')"
[ -n "$arch" ] || { echo "box-gate: rustc doesn't say which processor this is" >&2; exit 1; }
proven="$(awk -v pair="(\"$system\", \"$arch\")," '
  /^const PROVEN: &\[\(&str, &str\)\] = &\[$/ { list = 1; next }
  list && /^\];$/ { ended = 1; exit }
  list { sub(/^ +/, ""); if ($0 ~ /^\("[a-z]+", "[a-z0-9_]+"\),$/) pairs++; else if ($0 !~ /^\/\//) exit; if ($0 == pair) found = 1 }
  END { if (ended && pairs) print (found ? "true" : "false") }' crates/witty-bluray/src/bdj/here.rs)"
case "$proven" in true | false) ;; *) echo "box-gate: bdj/here.rs has no list of proven systems that can be read" >&2; exit 1 ;; esac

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
