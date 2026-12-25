// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package p;

/** build.sh marks this class file as of Java 1.4, as most discs' are: Java checks those another way. */
final class Old {
    private Old() {}
    static int sum(int[] of) {
        int n = 0;
        for (int i = 0; i < of.length; i++) if (of[i] > 0) n += of[i];
        return n;
    }
}
