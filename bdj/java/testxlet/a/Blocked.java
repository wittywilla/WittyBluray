// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/**
 * Probes that name a class disc code must not be able to link: apart from the rest, and each in a class of its own, as
 * Java may refuse a whole class for one name in it.
 */
final class Blocked {
    private Blocked() {}
    static final class ServerSocket {
        static void go(String port) throws Exception { new java.net.ServerSocket(Integer.parseInt(port)); }
    }
    /** A socket of its own is enough: nothing after it may throw. */
    static final class Datagram {
        static void go(String port) throws Exception { new java.net.DatagramSocket().close(); }
    }
    static final class Channel {
        static void go(String port) throws Exception { java.nio.channels.SocketChannel.open(new java.net.InetSocketAddress("127.0.0.1", Integer.parseInt(port))); }
    }
    static final class UrlConnection {
        static void go(String u) throws Exception { new java.net.URL(u).openConnection().connect(); }
    }
    static final class Nio {
        static boolean go(String p) throws Exception { return java.nio.file.Files.readAllBytes(java.nio.file.Paths.get(p)).length > 0; }
    }
    static final class Descriptor {
        static boolean go() throws Exception { return java.io.FileDescriptor.out != null; }
    }
    /** A file that is no zip was opened all the same. */
    static final class ZipFile {
        static boolean go(String p) throws Exception {
            try { new java.util.zip.ZipFile(p); } catch (java.util.zip.ZipException e) { return true; }
            return true;
        }
    }
    static final class PrintStream {
        static boolean go(String p) throws Exception { new java.io.PrintStream(p).close(); return true; }
    }
    static final class Host {
        static boolean go() { witty.bdj.Host.log("a disc reached the link"); return true; }
    }
    static final class OwnLoader {
        static boolean go() throws Exception { return new Own().make() != null; }
    }
    private static final class Own extends ClassLoader {
        /** Java complaining of the bytes has taken them. */
        Object make() {
            byte[] b = new byte[8];
            try { return defineClass("x.Y", b, 0, b.length); } catch (ClassFormatError e) { return e; }
        }
    }
    static final class Reflect {
        static boolean go() throws Exception { return String.class.getMethod("length").invoke("x") != null; }
    }
    static final class Handles {
        static boolean go() throws Exception { return java.lang.invoke.MethodHandles.lookup() != null; }
    }
    static final class Proxy {
        static boolean go() throws Exception {
            return java.lang.reflect.Proxy.newProxyInstance(null, new Class[] {Runnable.class}, new java.lang.reflect.InvocationHandler() {
                public Object invoke(Object o, java.lang.reflect.Method m, Object[] a) { return null; }
            }) != null;
        }
    }
    static final class Serial {
        static boolean go() throws Exception { return new java.io.ObjectInputStream(new java.io.ByteArrayInputStream(new byte[] {(byte) 0xac, (byte) 0xed, 0, 5})) != null; }
    }
    /** No system has this program, so nothing ever starts. "Not found" means that it was looked for: it got through. */
    private static final String NO_PROGRAM = "witty-no-such-program";
    static final class Process {
        static boolean go() {
            try { new ProcessBuilder(NO_PROGRAM).start(); } catch (java.io.IOException e) { return true; }
            return true;
        }
    }
    static final class Exec {
        static boolean go() {
            try { Runtime.getRuntime().exec(NO_PROGRAM); } catch (java.io.IOException e) { return true; }
            return true;
        }
    }
    static final class Desktop {
        static boolean go() throws Exception { java.awt.Desktop.isDesktopSupported(); return true; }
    }
}
