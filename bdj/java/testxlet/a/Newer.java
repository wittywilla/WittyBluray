// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/** Methods Java 9 and later added to classes a disc may link: compiled against the JDK that builds this, for Java 8. */
final class Newer {
    private Newer() {}
    private static final class Own extends Thread {}
    private static final class Nothing implements Runnable {
        public void run() {}
    }
    static boolean module() throws Exception { return Class.forName(Object.class.getModule(), "java.lang.ProcessBuilder") != null; }
    static boolean moduleOf() { return Object.class.getModule() != null; }
    static boolean nest() { return java.util.Map.Entry.class.getNestHost() != null; }
    static boolean virtual() { return Thread.startVirtualThread(new Nothing()) != null; }
    static boolean virtualOfOwn() { return Own.startVirtualThread(new Nothing()) != null; }
    static boolean inherited() { return Own.ofVirtual() != null; }
    static boolean fileChannel(String p) throws Exception {
        java.io.FileInputStream in = new java.io.FileInputStream(p);
        try { return in.getChannel() != null; } finally { in.close(); }
    }
    static boolean schema(String at) throws Exception {
        org.w3c.dom.Document d = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder().newDocument();
        return d.getDomConfig().canSetParameter("schema-location", at);
    }
    static boolean executor() { return java.util.concurrent.Executors.newVirtualThreadPerTaskExecutor() != null; }
}
