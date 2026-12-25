// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.security.NoSuchAlgorithmException;
import java.security.Provider;
import java.security.SecureRandom;
import java.security.SecureRandomSpi;
import java.security.Security;

/**
 * Chance from the operating system alone, where Java would mix its own (Windows): Java starts its own from a list of
 * things about the computer, some of which this runtime has no classes for. Here each byte is the system's.
 */
public final class Chance extends SecureRandomSpi {
    private static final long serialVersionUID = 1;
    private static final String OWN = "DRBG";
    // How much is asked for at a time: Java takes at most 64 KB of the system in one go.
    private static final int MOST = 4096;
    private final SecureRandom system;

    public Chance() throws NoSuchAlgorithmException {
        // Only its generateSeed is used, which hands on what the system gives. It mixes nothing until asked for more.
        system = SecureRandom.getInstance(OWN);
    }

    private static final class Named extends Provider {
        private static final long serialVersionUID = 1;

        @SuppressWarnings("deprecation") // the other way to say the version came after Java 8
        Named() {
            super("Witty", 1.0, "Chance from the operating system");
            put("SecureRandom.System", Chance.class.getName());
            put("SecureRandom.System ThreadSafe", "true");
        }
    }

    /**
     * Before anything asks for chance or a sum. Linux and macOS give Java the system's own chance already. The runtime
     * comes without encrypted connections, so the part of Java for them is taken off the list of those it asks: else a
     * sum it doesn't know would end in that part's missing class.
     */
    static void install() {
        java.util.List<String> parts = new java.util.ArrayList<String>();
        int all = 0;
        for (String p; (p = Security.getProperty("security.provider." + (all + 1))) != null; all++) {
            if (!p.equals("SunJSSE")) parts.add(p);
        }
        // The list ends at the first number that is missing, and one can't be taken away: the last is named again.
        for (int i = 0; i < all && !parts.isEmpty(); i++) {
            Security.setProperty("security.provider." + (i + 1), parts.get(Math.min(i, parts.size() - 1)));
        }
        if (new SecureRandom().getAlgorithm().equals(OWN)) Security.insertProviderAt(new Named(), 1);
    }

    /** What the system gives needs nothing added. */
    protected void engineSetSeed(byte[] seed) {}

    protected void engineNextBytes(byte[] to) {
        for (int at = 0; at < to.length; ) {
            byte[] b = system.generateSeed(Math.min(MOST, to.length - at));
            java.lang.System.arraycopy(b, 0, to, at, b.length);
            at += b.length;
        }
    }

    protected byte[] engineGenerateSeed(int n) {
        byte[] b = new byte[n];
        engineNextBytes(b);
        return b;
    }
}
