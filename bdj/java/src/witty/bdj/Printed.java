// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

/**
 * What is printed in a room, sent to the server a line at a time as log messages: a room's error stream is read only
 * when it is over. Whoever prints more than a hundred lines a second waits.
 */
final class Printed extends OutputStream {
    private static final int LONGEST = 4096, A_SECOND = 100;
    private final byte[] line = new byte[LONGEST];
    private int n, lines;
    private long second = java.lang.System.nanoTime();

    public synchronized void write(int b) {
        if (b == '\n') end();
        else if (n < LONGEST) line[n++] = (byte) b;
    }

    private void end() {
        String s = new String(line, 0, n, StandardCharsets.UTF_8);
        n = 0;
        long now = java.lang.System.nanoTime();
        if (now - second >= 1000000000L) {
            second = now;
            lines = 0;
        }
        if (++lines > A_SECOND) {
            try {
                Thread.sleep(20);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }
        Host.log(s);
    }
}
