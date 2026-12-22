// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/** Probes that name a class disc code must not be able to link: kept apart, so that only calling one fails. */
final class Blocked {
    private Blocked() {}
    static void serverSocket(String port) throws Exception { new java.net.ServerSocket(Integer.parseInt(port)); }
    /** A socket of its own is enough: nothing after it may throw. */
    static void datagram(String port) throws Exception { new java.net.DatagramSocket().close(); }
    static void channel(String port) throws Exception { java.nio.channels.SocketChannel.open(new java.net.InetSocketAddress("127.0.0.1", Integer.parseInt(port))); }
    static void urlConnection(String u) throws Exception { new java.net.URL(u).openConnection().connect(); }
    static boolean nio(String p) throws Exception { return java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(p)).length > 0; }
    static boolean descriptor() throws Exception { return java.io.FileDescriptor.out != null; }
    /** A file that is no zip was opened all the same. */
    static boolean zipFile(String p) throws Exception {
        try { new java.util.zip.ZipFile(p); } catch (java.util.zip.ZipException e) { return true; }
        return true;
    }
    static boolean printStream(String p) throws Exception { new java.io.PrintStream(p).close(); return true; }
    static boolean host() { witty.bdj.Host.log("a disc reached the link"); return true; }
    static boolean ownLoader() throws Exception { return new Own().make() != null; }
    private static final class Own extends ClassLoader {
        /** Java complaining of the bytes has taken them. */
        Object make() {
            byte[] b = new byte[8];
            try { return defineClass("x.Y", b, 0, b.length); } catch (ClassFormatError e) { return e; }
        }
    }
    static boolean reflect() throws Exception { return String.class.getMethod("length").invoke("x") != null; }
    static boolean handles() throws Exception { return java.lang.invoke.MethodHandles.lookup() != null; }
    static boolean proxy() throws Exception {
        return java.lang.reflect.Proxy.newProxyInstance(null, new Class[] {Runnable.class}, new java.lang.reflect.InvocationHandler() {
            public Object invoke(Object o, java.lang.reflect.Method m, Object[] a) { return null; }
        }) != null;
    }
    static boolean serial() throws Exception { return new java.io.ObjectInputStream(new java.io.ByteArrayInputStream(new byte[] {(byte) 0xac, (byte) 0xed, 0, 5})) != null; }
    /** No system has this program, so nothing ever starts. "Not found" means that it was looked for: it got through. */
    private static final String NO_PROGRAM = "witty-no-such-program";
    static boolean process() {
        try { new ProcessBuilder(NO_PROGRAM).start(); } catch (java.io.IOException e) { return true; }
        return true;
    }
    static boolean exec() {
        try { Runtime.getRuntime().exec(NO_PROGRAM); } catch (java.io.IOException e) { return true; }
        return true;
    }
    static boolean desktop() throws Exception { java.awt.Desktop.isDesktopSupported(); return true; }
}
