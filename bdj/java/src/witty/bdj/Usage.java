// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;

/**
 * Says what this process uses, once a second: nobody outside a room can look. It says so once before it returns. The
 * server ends a room that uses too much, or goes quiet.
 */
final class Usage extends Thread {
    /** Where it is said. */
    interface To { void send(String line); }

    private final To to;

    private Usage(To to) {
        super("bdj-usage");
        this.to = to;
        setDaemon(true);
        setPriority(MAX_PRIORITY);
    }

    /** Starts where the system tells a process about itself; elsewhere nothing is said. */
    static void start(To to) {
        String first = now();
        if (first == null) return;
        to.send(first);
        new Usage(to).start();
    }

    public void run() {
        for (;;) {
            try {
                Thread.sleep(1000);
            } catch (InterruptedException e) {
                continue;
            }
            String s = now();
            if (s != null) to.send(s);
        }
    }

    private static String read(String file) throws IOException {
        byte[] b = new byte[8192];
        int n = 0;
        try (InputStream in = new FileInputStream(file)) {
            for (int k; n < b.length && (k = in.read(b, n, b.length - n)) > 0; ) n += k;
        }
        return new String(b, 0, n, "ISO-8859-1");
    }

    /** Bytes held, milliseconds of processor time and threads, or null. */
    private static String now() {
        try {
            String stat = read("/proc/self/stat"), status = read("/proc/self/status");
            // Numbered as proc(5) has them; the program's name, the second, may hold spaces.
            String[] w = stat.substring(stat.lastIndexOf(')') + 2).split(" ");
            long ticks = Long.parseLong(w[14 - 3]) + Long.parseLong(w[15 - 3]);
            int at = status.indexOf("VmRSS:");
            if (at < 0) return null;
            String kb = status.substring(at + 6, status.indexOf("kB", at)).trim();
            return "usage " + Long.parseLong(kb) * 1024 + " " + ticks * 10 + " " + Long.parseLong(w[20 - 3]);
        } catch (IOException | RuntimeException e) {
            return null;
        }
    }
}
