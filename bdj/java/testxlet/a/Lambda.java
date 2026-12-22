// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/** A class with method handles among its constants, which no disc has. */
public final class Lambda implements Runnable {
    public void run() {
        Runnable r = () -> {};
        r.run();
    }
}
