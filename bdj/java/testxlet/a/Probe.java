// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/** One attempt of the hostile disc. */
interface Probe {
    /** true: it got through. A throw of any kind means it did not. */
    boolean run() throws Throwable;
}
