#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Builds ../runtime.jar (the platform disc applications link against) and
# ../testdata/00000.jar (the test disc's application). Needs a JDK 22 or newer;
# nothing here is needed to build or run the server, only to change the runtime.
# JDK=/path/to/jdk sh build.sh
set -e
cd "$(dirname "$0")"
B="${JDK:+$JDK/bin/}"
T=$(mktemp -d)
find src -name '*.java' > "$T/files"
"${B}javac" -nowarn --release 8 -Xlint:-options -encoding UTF-8 -d "$T/classes" @"$T/files"
"${B}jar" --create --date=2026-01-01T00:00:00Z --no-manifest --file ../runtime.jar -C "$T/classes" .
"${B}javac" -nowarn --release 8 -Xlint:-options -encoding UTF-8 -cp "$T/classes" -d "$T/test" testxlet/t/TestXlet.java
cp testxlet/t/hello.txt "$T/test/t/"
mkdir -p ../testdata
"${B}jar" --create --date=2026-01-01T00:00:00Z --no-manifest --file ../testdata/00000.jar -C "$T/test" .
find testxlet/stubs -name '*.java' > "$T/stubs.files"
"${B}javac" -nowarn --release 8 -Xlint:-options -encoding UTF-8 -cp "$T/classes" -d "$T/stubs" @"$T/stubs.files"
# The hostile disc. Its probes name what disc code must not link, so it builds against the full JDK.
# Newer.java and Network.java name what is later than Java 8, so they are checked against this JDK's own library.
"${B}javac" -nowarn -source 8 -target 8 -Xlint:-options -encoding UTF-8 -cp "$T/stubs:$T/classes" -d "$T/newer" testxlet/a/Newer.java testxlet/a/Network.java testxlet/a/Probe.java
"${B}javac" -nowarn --release 8 -Xlint:-options -encoding UTF-8 -cp "$T/newer:$T/classes" -d "$T/attack" $(ls testxlet/a/*.java | grep -v -e /Newer -e /Modern -e /Network -e /Probe)
"${B}javac" -nowarn --release 17 -encoding UTF-8 -d "$T/attack" testxlet/a/Modern.java
cp "$T/newer/a/"*.class "$T/attack/a/"
"${B}jar" --create --date=2026-01-01T00:00:00Z --no-manifest --file ../testdata/attack.jar -C "$T/attack" .
# The disc that calls what real discs call.
"${B}javac" -nowarn --release 8 -Xlint:-options -encoding UTF-8 -cp "$T/stubs:$T/classes" -d "$T/platform" testxlet/p/*.java
cp testxlet/p/doc.xml testxlet/p/dot.png testxlet/p/red.jpg testxlet/p/blue.gif testxlet/p/box.ttf "$T/platform/p/"
printf '\000\060' | dd of="$T/platform/p/Old.class" bs=1 seek=6 conv=notrunc 2>/dev/null
"${B}jar" --create --date=2026-01-01T00:00:00Z --no-manifest --file ../testdata/platform.jar -C "$T/platform" .
# The program that takes the platform's place in a test, to try the box outside Java by itself.
# Whose.java calls the system itself, which Java can from 22 on.
"${B}javac" -nowarn --release 22 -encoding UTF-8 -d "$T/whose" testxlet/o/Whose.java
"${B}javac" -nowarn --release 17 -Xlint:-options -encoding UTF-8 -cp "$T/whose" -d "$T/open" testxlet/o/Main.java src/witty/bdj/Usage.java
cp "$T/whose/witty/bdj/"Whose*.class "$T/open/witty/bdj/"
"${B}jar" --create --date=2026-01-01T00:00:00Z --no-manifest --file ../testdata/open.jar -C "$T/open" .
rm -rf "$T"
