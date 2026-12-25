// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim;

import java.io.IOException;
import witty.bdj.Host;

/** Where a disc's code may read and write. Everything else does not exist for it. */
final class Roots {
    private Roots() {}

    /** Most a disc may store in its persistent area and temporary area. */
    static final long QUOTA = 64L << 20;
    private static long used = -1;

    /** The file behind a name; every message about it has the name alone. */
    static java.io.File resolve(String path, boolean write) throws IOException {
        if (path == null) throw new NullPointerException();
        java.io.File f = plain(path) ? Host.real(path, write) : null;
        if (f == null) throw new java.io.FileNotFoundException(path + " is not available to disc applications");
        return f;
    }

    /** The same for opening it, so that Java has nothing to say about the real one. */
    static java.io.File open(String path, boolean write) throws java.io.FileNotFoundException {
        java.io.File f;
        try {
            f = resolve(path, write);
        } catch (java.io.FileNotFoundException e) {
            throw e;
        } catch (IOException e) {
            throw new java.io.FileNotFoundException(path);
        }
        java.io.File in = f.getParentFile();
        boolean ok = f.exists() ? f.isFile() && (write ? f.canWrite() : f.canRead()) : write && in != null && in.isDirectory();
        if (!ok) throw new java.io.FileNotFoundException(path + " (No such file or directory)");
        return f;
    }

    /** A name in full: one that isn't is the disc's. */
    static String full(String path) {
        return new java.io.File(path).isAbsolute() ? path : Host.DISC + java.io.File.separator + path;
    }

    /**
     * Windows gives some names a meaning of their own, and only asking about a share
     * name already reaches over the network: \\host\share, \\.\device and a file's
     * alternate streams never name anything a disc owns.
     */
    static boolean plain(String path) {
        if (java.io.File.separatorChar != '\\') return path.indexOf('\0') < 0;
        if (path.indexOf('\0') >= 0 || path.startsWith("\\\\") || path.startsWith("//") || path.startsWith("\\/") || path.startsWith("/\\")) return false;
        int colon = path.indexOf(':');
        return colon < 0 || (colon == 1 && path.indexOf(':', 2) < 0);
    }

    static boolean known(String path) {
        try {
            resolve(path, false);
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    static synchronized void charge(long n) throws IOException {
        if (used < 0) used = Host.stored();
        if (used + n > QUOTA) throw new IOException("the disc's storage is full");
        used += n;
    }

    static synchronized void refund(long n) {
        if (used >= n) used -= n;
    }
}
