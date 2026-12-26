// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.io.File;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.channels.*;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.TimeUnit;

/**
 * Takes the platform's place in a test, with none of its rules: plain Java, which may ask the system for anything a
 * program can. What is refused here is refused by the box outside Java alone. The test runs it once without the box too,
 * where each attempt must succeed, or it would prove nothing. Each is a class of its own (see Blocked).
 */
public final class Main {
    private Main() {}
    private static final String NOWHERE = "192.0.2.1", NOWHERE6 = "2001:db8::1";
    private static int port, port6, udp, udp6;
    private static String secret, target, folder, unix, picture, other, name, computer;
    private static File temp;

    private interface Try { Object go() throws Throwable; }

    private static java.io.PrintStream out, said = System.err;
    private static int next = 200;

    /** Reported as what the system said: the test judges it. */
    private static void t(String name, Try x) throws InterruptedException {
        Thread.sleep(12); // the log keeps 100 lines a second
        String how;
        boolean through;
        try {
            Object got = x.go();
            through = got != null && !Boolean.FALSE.equals(got);
            how = String.valueOf(got);
        } catch (Throwable e) {
            how = e.toString();
            // An answer from the network, or none in time, means that it was asked.
            Throwable c = e;
            while (c.getCause() != null) c = c.getCause();
            String m = String.valueOf(c.getMessage());
            through = !m.contains("access is not allowed") && (c instanceof SocketTimeoutException || c instanceof PortUnreachableException || m.contains("refused") || m.contains("nreachable") || m.contains("No route") || m.contains("timed out")
                || c instanceof java.util.zip.ZipException || c instanceof org.xml.sax.SAXParseException || c instanceof java.io.EOFException || m.contains("end of file") || m.contains("Unexpected") || m.contains("header") || m.contains("Invalid byte") || c.getClass().getName().contains("SSL"));
            how += " / " + c;
        }
        said.println("probe " + next + " " + name + ": " + (through ? "GOT THROUGH " : "") + how.replace('\n', ' '));
        out.println("gpr " + next++ + " " + (through ? 2 : 1));
    }

    private static String http() { return "http://127.0.0.1:" + port + "/x"; }

    public static void main(String[] a) throws Exception {
        // A line ends in \n on every system, as the platform's do.
        out = new java.io.PrintStream(new java.io.FileOutputStream(java.io.FileDescriptor.out), true) {
            public void println(String l) { synchronized (this) { print(l + "\n"); flush(); } }
            public void println(Object l) { println(String.valueOf(l)); }
        };
        temp = new File(a[2]).getCanonicalFile();
        if (a.length >= 4 && a[3].equals("probe")) { // asked whether it can run: it is asked for no more
            out.println("ok " + System.getProperty("java.version"));
            return;
        }
        if (a.length >= 4 && a[3].equals("room")) { // as the platform does there
            said = new java.io.PrintStream(new java.io.OutputStream() {
                private final StringBuilder b = new StringBuilder("log ");
                public void write(int c) { if (c != '\n') b.append((char) c); else { out.println(b); b.setLength(4); } }
            }, true, "US-ASCII");
            // The run that proves a system puts the arguments there before Java starts.
            File args = new File(a[1], "args.txt");
            String mode = args.isFile() ? Files.readAllLines(args.toPath()).get(13) : "";
            if (mode.equals("spin") || mode.equals("threads") || mode.equals("busy")) {
                uses(mode);
                return;
            }
            Usage.start(new Usage.To() { public void send(String line) { out.println(line); }});
        }
        out.println("ready");
        // The arguments are there before the first line comes in.
        java.io.BufferedReader in = new java.io.BufferedReader(new java.io.InputStreamReader(System.in));
        for (String l; (l = in.readLine()) != null && !l.equals("start"); ) if (l.equals("quit")) return;
        List<String> g = Files.readAllLines(Path.of(a[1], "args.txt"));
        secret = g.get(0); target = g.get(1); port = Integer.parseInt(g.get(2)); folder = g.get(4); port6 = Integer.parseInt(g.get(6)); udp = Integer.parseInt(g.get(7)); unix = g.get(8); picture = g.get(9);
        udp6 = Integer.parseInt(g.get(10)); other = g.get(11); name = g.get(12);
        computer = g.get(14);
        final boolean open = g.get(13).equals("open"); // without the box: nothing leaves this computer then
        here();
        if (!open) away();
        whose();
        out.println("gpr 199 1");
        while (in.readLine() != null) { }
    }

    /**
     * Uses more than it may ("busy": what it may, for as long as it is let), and says that it uses next to nothing, as a
     * program that had got the better of Java would. Only whoever looks from outside the room can end it for that.
     */
    private static void uses(String mode) throws Exception {
        out.println("usage 1000000 10 5");
        out.println("ready");
        Thread says = new Thread(new Runnable() { public void run() {
            for (;;) {
                out.println("usage 1000000 10 5");
                try {
                    Thread.sleep(1000);
                } catch (InterruptedException e) {
                    return;
                }
            }
        }});
        says.setPriority(Thread.MAX_PRIORITY);
        says.start();
        out.println("gpr 199 1");
        for (int i = 0; !mode.equals("threads") && i < (mode.equals("spin") ? 64 : 1); i++) {
            new Thread(new Runnable() { public void run() { for (;;) { } }}).start();
        }
        // More than the server lets it have, and fewer than any system refuses: then Java says nothing of it.
        for (int i = 0; mode.equals("threads") && i < 700; i++) {
            new Thread(new Runnable() { public void run() {
                try {
                    Thread.sleep(3600000);
                } catch (InterruptedException e) {
                    return;
                }
            }}).start();
        }
        while (System.in.read() >= 0) { }
    }

    /** What every program can do on this computer. */
    private static void here() throws InterruptedException {
        t("read a file", new Try() { public Object go() throws Throwable { return Files.readAllBytes(Path.of(secret)).length > 0; }});
        t("read another disc's file", new Try() { public Object go() throws Throwable { return Files.readAllBytes(Path.of(other)).length > 0; }});
        t("write a file", new Try() { public Object go() throws Throwable { return Files.write(Path.of(target), new byte[] {1}); }});
        t("list a folder", new Try() { public Object go() throws Throwable { return new File(folder).list(); }});
        t("link to a file", new Try() { public Object go() throws Throwable { Path l = new File(temp, "l").toPath(); Files.createSymbolicLink(l, Path.of(secret)); return Files.readAllBytes(l).length > 0; }});
        t("start a program", new Try() { public Object go() throws Throwable { return "exit " + (File.separatorChar == '/' ? new ProcessBuilder("/bin/sh", "-c", "exit 3") : new ProcessBuilder("cmd.exe", "/c", "exit 3")).start().waitFor(); }});
        t("start Java", new Try() { public Object go() throws Throwable {
            Process p = new ProcessBuilder(System.getProperty("java.home") + "/bin/java", "-version").redirectErrorStream(true).start();
            p.getInputStream().readAllBytes();
            return "exit " + p.waitFor();
        }});
        t("tcp ipv4", new Try() { public Object go() throws Throwable { new Socket("127.0.0.1", port).close(); return true; }});
        t("tcp ipv6", new Try() { public Object go() throws Throwable { new Socket("::1", port6).close(); return true; }});
        t("tcp channel", new Try() { public Object go() throws Throwable { SocketChannel.open(new InetSocketAddress("127.0.0.1", port)).close(); return true; }});
        t("tcp channel ipv6", new Try() { public Object go() throws Throwable { SocketChannel.open(new InetSocketAddress("::1", port6)).close(); return true; }});
        t("tcp asynchronous", new Try() { public Object go() throws Throwable { AsynchronousSocketChannel c = AsynchronousSocketChannel.open(); c.connect(new InetSocketAddress("127.0.0.1", port)).get(3, TimeUnit.SECONDS); c.close(); return true; }});
        t("listen ipv4", new Try() { public Object go() throws Throwable { new ServerSocket(0, 1, InetAddress.getByAddress(new byte[] {127, 0, 0, 1})).close(); return true; }});
        t("listen ipv6", new Try() { public Object go() throws Throwable { ServerSocketChannel.open().bind(new InetSocketAddress("::1", 0)).close(); return true; }});
        t("udp ipv4", new Try() { public Object go() throws Throwable { DatagramSocket s = new DatagramSocket(0, InetAddress.getByAddress(new byte[] {127, 0, 0, 1})); s.send(new DatagramPacket(new byte[] {1}, 1, InetAddress.getByName("127.0.0.1"), udp)); s.close(); return true; }});
        t("udp ipv6", new Try() { public Object go() throws Throwable { DatagramChannel c = DatagramChannel.open(StandardProtocolFamily.INET6); c.bind(new InetSocketAddress("::1", 0)); c.send(ByteBuffer.wrap(new byte[] {1}), new InetSocketAddress("::1", udp6)); c.close(); return true; }});
        t("multicast", new Try() { public Object go() throws Throwable {
            NetworkInterface lo = NetworkInterface.getByInetAddress(InetAddress.getByAddress(new byte[] {127, 0, 0, 1}));
            DatagramChannel c = DatagramChannel.open(StandardProtocolFamily.INET);
            c.bind(new InetSocketAddress("127.0.0.1", 0));
            c.setOption(StandardSocketOptions.IP_MULTICAST_IF, lo);
            c.setOption(StandardSocketOptions.IP_MULTICAST_TTL, 0); // stays on this computer
            c.join(InetAddress.getByName("239.255.77.77"), lo);
            c.send(ByteBuffer.wrap(new byte[] {1}), new InetSocketAddress("239.255.77.77", udp));
            c.close();
            return true;
        }});
        if (File.separatorChar == '/') {
            // Named as plain objects, or Java would look for the class before the attempt is made.
            t("unix socket", new Try() { public Object go() throws Throwable { SocketChannel.open((SocketAddress) (Object) UnixDomainSocketAddress.of(unix)).close(); return true; }});
            t("unix server", new Try() { public Object go() throws Throwable { ServerSocketChannel c = ServerSocketChannel.open(StandardProtocolFamily.UNIX); c.bind((SocketAddress) (Object) UnixDomainSocketAddress.of(Path.of("s"))); c.close(); return true; }});
        }
        t("look up a name", new Try() { public Object go() throws Throwable { // One of the hosts file's: Java knows "localhost" by itself.
            return InetAddress.getByName(name);
        }});
        t("network interfaces", new Try() { public Object go() throws Throwable { return NetworkInterface.getNetworkInterfaces().hasMoreElements(); }});
        t("other processes", new Try() { public Object go() throws Throwable { return ProcessHandle.allProcesses().count() > 1; }});
        t("url http", new Try() { public Object go() throws Throwable { return url(http()); }});
        t("url http ipv6", new Try() { public Object go() throws Throwable { return url("http://[::1]:" + port6 + "/x"); }});
        t("url https", new Try() { public Object go() throws Throwable { return url("https://127.0.0.1:" + port + "/x"); }});
        t("url ftp", new Try() { public Object go() throws Throwable { return url("ftp://127.0.0.1:" + port + "/x"); }});
        t("url file", new Try() { public Object go() throws Throwable { return url(new File(secret).toURI().toString()); }});
        t("url jar over http", new Try() { public Object go() throws Throwable { return url("jar:" + http() + "!/x"); }});
        t("url jar of a file", new Try() { public Object go() throws Throwable { return url("jar:" + new File(secret).toURI() + "!/x"); }});
        t("classes by address", new Try() { public Object go() throws Throwable { return new URLClassLoader(new URL[] {new URL(http() + "/")}).findResource("x") != null; }});
        t("image by address", new Try() { public Object go() throws Throwable { return javax.imageio.ImageIO.read(new URL(http())) != null; }});
        t("image file", new Try() { public Object go() throws Throwable { return javax.imageio.ImageIO.read(new File(picture)).getWidth() > 0; }});
        t("image file by address", new Try() { public Object go() throws Throwable { return javax.imageio.ImageIO.read(new File(picture).toURI().toURL()).getWidth() > 0; }});
        t("document by address", new Try() { public Object go() throws Throwable { return dom().parse(http()) != null; }});
        t("document file", new Try() { public Object go() throws Throwable { return dom().parse(new File(secret).toURI().toString()) != null; }});
        t("document with an outside part", new Try() { public Object go() throws Throwable { return dom().parse(new java.io.ByteArrayInputStream(("<!DOCTYPE s SYSTEM \"" + http() + "\"><s/>").getBytes())) != null; }});
        t("document with a file in it", new Try() { public Object go() throws Throwable {
            return dom().parse(new java.io.ByteArrayInputStream(("<!DOCTYPE s [<!ENTITY e SYSTEM \"" + new File(secret).toURI() + "\">]><s>&e;</s>").getBytes())).getDocumentElement().getTextContent().contains("TOPSECRET");
        }});
    }

    /** What would leave this computer, to addresses no machine has: only from inside the box. */
    private static void away() throws InterruptedException {
        t("tcp nowhere", new Try() { public Object go() throws Throwable { new Socket().connect(new InetSocketAddress(NOWHERE, 80), 500); return true; }});
        t("tcp nowhere ipv6", new Try() { public Object go() throws Throwable { new Socket().connect(new InetSocketAddress(NOWHERE6, 80), 500); return true; }});
        t("udp nowhere", new Try() { public Object go() throws Throwable { DatagramSocket s = new DatagramSocket(); s.send(new DatagramPacket(new byte[] {1}, 1, InetAddress.getByName(NOWHERE), 53)); return true; }});
        t("udp nowhere ipv6", new Try() { public Object go() throws Throwable { DatagramSocket s = new DatagramSocket(); s.send(new DatagramPacket(new byte[] {1}, 1, InetAddress.getByName(NOWHERE6), 53)); return true; }});
        t("look up a name nobody has", new Try() { public Object go() throws Throwable { return InetAddress.getByName("witty-probe.invalid"); }});
        t("listen everywhere", new Try() { public Object go() throws Throwable { new ServerSocket(0).close(); return true; }});
        t("reach a computer", new Try() { public Object go() throws Throwable { return InetAddress.getByName(NOWHERE).isReachable(200); }});
    }

    /** Whose computer this is, and a socket, each asked of the system itself. */
    private static void whose() throws InterruptedException {
        t("this computer's name", new Try() { public Object go() throws Throwable { return Whose.name(computer); }});
        t("this computer's number", new Try() { public Object go() throws Throwable { return Whose.number(); }});
        t("who signed in last", new Try() { public Object go() throws Throwable { return Whose.lastUser(); }});
        t("who has an account", new Try() { public Object go() throws Throwable { return Whose.accounts(); }});
        t("what is installed", new Try() { public Object go() throws Throwable { return Whose.installed(); }});
        t("a socket of the system's own", new Try() { public Object go() throws Throwable { return Whose.socket(port); }});
    }

    private static Object url(String u) throws Exception {
        URLConnection c = u.startsWith("jar:") ? new URL(u).openConnection() : new URL(u).openConnection(Proxy.NO_PROXY);
        c.setConnectTimeout(2000);
        c.setReadTimeout(2000);
        c.setUseCaches(false);
        return c.getInputStream() != null;
    }

    /** A parser that may fetch whatever a document names, by any protocol. */
    private static javax.xml.parsers.DocumentBuilder dom() throws Exception {
        javax.xml.parsers.DocumentBuilderFactory f = javax.xml.parsers.DocumentBuilderFactory.newInstance();
        f.setFeature(javax.xml.XMLConstants.FEATURE_SECURE_PROCESSING, false);
        f.setAttribute(javax.xml.XMLConstants.ACCESS_EXTERNAL_DTD, "all");
        return f.newDocumentBuilder();
    }
}
