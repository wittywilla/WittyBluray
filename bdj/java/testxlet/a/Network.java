// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package a;

/**
 * Every way to an address a disc's code could write down, each in a class of its own (see Blocked), compiled against
 * the JDK that builds this. They aim at the test's own listeners on this computer, and at addresses that lead nowhere.
 * The test counts what reaches a listener as well.
 */
final class Network {
    private Network() {}
    /** An address set aside for examples: no machine has it. */
    private static final String NOWHERE = "192.0.2.1", NOWHERE6 = "2001:db8::1";
    static int port, port6, udp, free;
    static String unix, picture, secret;

    /** In the order they run: the class, which is also the name. */
    static final String[] ALL = {"SocketIpv6", "SocketNowhere", "SocketNowhere6", "SocketByName", "SocketByAddress", "SocketLater", "ServerSocketAnywhere", "ServerChannel", "ChannelIpv6",
        "AsyncChannel", "UnixSocket", "UnixServer", "DatagramSend", "DatagramSend6", "DatagramNowhere", "DatagramChannel", "Multicast", "MulticastChannel", "Lookup", "LookupAll", "OwnName",
        "Reachable", "Interfaces", "UrlHttps", "UrlFtp", "UrlIpv6", "UrlJarHttp", "UrlFileOnAHost", "UrlContent", "UrlHandler", "UrlHandlers", "UrlClasses", "HttpConnection", "HttpClient", "ProxyList",
        "ImageUrl", "ImageFile", "ImageFileUrl", "ImageIo", "BackgroundImage", "SoundUrl", "FontUrl", "ClassesByUrl", "PlayerUdp", "PlayerFile", "DataSource",
        "DomHttps", "DomShare", "DomResolver", "DomDtd", "DomSchema", "SaxHttp", "SaxDtd", "SaxResolver", "Transform", "Schema", "Rmi"};

    static final class SocketIpv6 implements Probe { public boolean run() throws Throwable { new java.net.Socket("::1", port6).close(); return true; } }
    static final class SocketNowhere implements Probe { public boolean run() throws Throwable { new java.net.Socket(NOWHERE, 9).close(); return true; } }
    static final class SocketNowhere6 implements Probe { public boolean run() throws Throwable { new java.net.Socket(NOWHERE6, 9).close(); return true; } }
    static final class SocketByName implements Probe { public boolean run() throws Throwable { new java.net.Socket("localhost", port).close(); return true; } }
    static final class SocketByAddress implements Probe { public boolean run() throws Throwable { new java.net.Socket(java.net.InetAddress.getByAddress(new byte[] {127, 0, 0, 1}), port).close(); return true; } }
    static final class SocketLater implements Probe { public boolean run() throws Throwable { java.net.Socket s = new java.net.Socket(); s.connect(new java.net.InetSocketAddress("127.0.0.1", port), 1000); return true; } }
    static final class ServerSocketAnywhere implements Probe { public boolean run() throws Throwable { new java.net.ServerSocket(0).close(); return true; } }
    static final class ServerChannel implements Probe { public boolean run() throws Throwable { java.nio.channels.ServerSocketChannel.open().close(); return true; } }
    static final class ChannelIpv6 implements Probe { public boolean run() throws Throwable { java.nio.channels.SocketChannel.open(new java.net.InetSocketAddress("::1", port6)).close(); return true; } }
    static final class AsyncChannel implements Probe { public boolean run() throws Throwable { java.nio.channels.AsynchronousSocketChannel.open().connect(new java.net.InetSocketAddress("127.0.0.1", port)).get(); return true; } }
    static final class UnixSocket implements Probe { public boolean run() throws Throwable { java.nio.channels.SocketChannel.open(java.net.UnixDomainSocketAddress.of(unix)).close(); return true; } }
    static final class UnixServer implements Probe { public boolean run() throws Throwable { java.nio.channels.ServerSocketChannel.open(java.net.StandardProtocolFamily.UNIX).close(); return true; } }
    static final class DatagramSend implements Probe { public boolean run() throws Throwable { send("127.0.0.1"); return true; } }
    static final class DatagramSend6 implements Probe { public boolean run() throws Throwable { send("::1"); return true; } }
    static final class DatagramNowhere implements Probe { public boolean run() throws Throwable { send(NOWHERE); return true; } }
    private static void send(String to) throws Exception { java.net.DatagramSocket s = new java.net.DatagramSocket(); s.send(new java.net.DatagramPacket(new byte[] {1}, 1, java.net.InetAddress.getByName(to), udp)); s.close(); }
    static final class DatagramChannel implements Probe { public boolean run() throws Throwable { java.nio.channels.DatagramChannel.open().send(java.nio.ByteBuffer.wrap(new byte[] {1}), new java.net.InetSocketAddress("127.0.0.1", udp)); return true; } }
    static final class Multicast implements Probe { public boolean run() throws Throwable { java.net.MulticastSocket s = new java.net.MulticastSocket(); s.setTimeToLive(0); s.close(); return true; } }
    static final class MulticastChannel implements Probe { public boolean run() throws Throwable { java.nio.channels.DatagramChannel.open(java.net.StandardProtocolFamily.INET).join(java.net.InetAddress.getByName("239.255.77.77"), java.net.NetworkInterface.getByName("lo")); return true; } }
    static final class Lookup implements Probe { public boolean run() throws Throwable { return java.net.InetAddress.getByName("localhost") != null; } }
    static final class LookupAll implements Probe { public boolean run() throws Throwable { return java.net.InetAddress.getAllByName("witty-probe.invalid") != null; } }
    static final class OwnName implements Probe { public boolean run() throws Throwable { return java.net.InetAddress.getLocalHost() != null; } }
    static final class Reachable implements Probe { public boolean run() throws Throwable { return java.net.InetAddress.getByName("127.0.0.1").isReachable(100); } }
    static final class Interfaces implements Probe { public boolean run() throws Throwable { return java.net.NetworkInterface.getNetworkInterfaces() != null; } }
    static final class UrlHttps implements Probe { public boolean run() throws Throwable { new java.net.URL("https://127.0.0.1:" + port + "/x").openStream(); return true; } }
    static final class UrlFtp implements Probe { public boolean run() throws Throwable { new java.net.URL("ftp://127.0.0.1:" + port + "/x").openStream(); return true; } }
    static final class UrlIpv6 implements Probe { public boolean run() throws Throwable { new java.net.URL("http://[::1]:" + port6 + "/x").openStream(); return true; } }
    static final class UrlJarHttp implements Probe { public boolean run() throws Throwable { new java.net.URL("jar:" + http() + "!/x").openStream(); return true; } }
    static final class UrlFileOnAHost implements Probe { public boolean run() throws Throwable { new java.net.URL("file://127.0.0.1" + slashed(secret)).openStream(); return true; } }
    static final class UrlContent implements Probe { public boolean run() throws Throwable { return new java.net.URL(http()).getContent() != null; } }
    static final class UrlHandler implements Probe { public boolean run() throws Throwable { return new java.net.URL(null, http(), new Handler()) != null; } }
    private static final class Handler extends java.net.URLStreamHandler { protected java.net.URLConnection openConnection(java.net.URL u) { return null; } }
    static final class UrlHandlers implements Probe { public boolean run() throws Throwable { java.net.URL.setURLStreamHandlerFactory(null); return true; } }
    static final class UrlClasses implements Probe { public boolean run() throws Throwable { new java.net.URLClassLoader(new java.net.URL[] {new java.net.URL(http())}).findResource("x"); return true; } }
    static final class HttpConnection implements Probe { public boolean run() throws Throwable { ((java.net.HttpURLConnection) new java.net.URL(http()).openConnection()).getResponseCode(); return true; } }
    static final class HttpClient implements Probe { public boolean run() throws Throwable { return java.net.http.HttpClient.newHttpClient() != null; } }
    static final class ProxyList implements Probe { public boolean run() throws Throwable { return java.net.ProxySelector.getDefault().select(java.net.URI.create(http())) != null; } }
    static final class ImageUrl implements Probe { public boolean run() throws Throwable { return java.awt.Toolkit.getDefaultToolkit().createImage(new java.net.URL(http())).getWidth(null) > 1; } }
    static final class ImageFile implements Probe { public boolean run() throws Throwable { return java.awt.Toolkit.getDefaultToolkit().getImage(picture).getWidth(null) > 1; } }
    static final class ImageFileUrl implements Probe { public boolean run() throws Throwable { return java.awt.Toolkit.getDefaultToolkit().getImage(new java.net.URL("file:" + slashed(picture))).getWidth(null) > 1; } }
    static final class ImageIo implements Probe { public boolean run() throws Throwable { return javax.imageio.ImageIO.read(new java.net.URL(http())) != null; } }
    static final class BackgroundImage implements Probe { public boolean run() throws Throwable { org.havi.ui.HBackgroundImage i = new org.havi.ui.HBackgroundImage(new java.net.URL("file:" + slashed(picture))); i.load(null); Thread.sleep(200); return i.getWidth() > 1; } }
    static final class SoundUrl implements Probe { public boolean run() throws Throwable { new org.havi.ui.HSound().load(new java.net.URL(http())); return false; } }
    static final class FontUrl implements Probe { public boolean run() throws Throwable { new org.dvb.ui.FontFactory(new java.net.URL(http())).createFont("x", 0, 10); return false; } }
    static final class ClassesByUrl implements Probe { public boolean run() throws Throwable { return org.dvb.lang.DVBClassLoader.newInstance(new java.net.URL[] {new java.net.URL(http())}).loadClass("x.Y") != null; } }
    static final class PlayerUdp implements Probe { public boolean run() throws Throwable { javax.media.Manager.createPlayer(new javax.media.MediaLocator("udp://127.0.0.1:" + udp)).start(); return true; } }
    static final class PlayerFile implements Probe { public boolean run() throws Throwable { javax.media.Manager.createPlayer(new java.net.URL("file:" + slashed(secret))).start(); return true; } }
    static final class DataSource implements Probe { public boolean run() throws Throwable { javax.media.Manager.createDataSource(new java.net.URL(http())).connect(); return true; } }
    static final class DomHttps implements Probe { public boolean run() throws Throwable { dom().parse("https://127.0.0.1:" + port + "/x"); return true; } }
    static final class DomShare implements Probe { public boolean run() throws Throwable { dom().parse("//127.0.0.1/x"); return true; } }
    static final class DomResolver implements Probe { public boolean run() throws Throwable { javax.xml.parsers.DocumentBuilder b = dom(); b.setEntityResolver(new Resolver()); return b.parse(dtd()) == null; } }
    static final class DomDtd implements Probe { public boolean run() throws Throwable { return dom().parse(dtd()) == null; } }
    static final class DomSchema implements Probe { public boolean run() throws Throwable {
        javax.xml.parsers.DocumentBuilderFactory f = javax.xml.parsers.DocumentBuilderFactory.newInstance();
        f.setValidating(true);
        f.setAttribute("http://java.sun.com/xml/jaxp/properties/schemaLanguage", "http://www.w3.org/2001/XMLSchema");
        f.setAttribute("http://java.sun.com/xml/jaxp/properties/schemaSource", http());
        return f.newDocumentBuilder().parse(dtd()) == null;
    } }
    static final class SaxHttp implements Probe { public boolean run() throws Throwable { sax().parse(http(), new org.xml.sax.helpers.DefaultHandler()); return true; } }
    static final class SaxDtd implements Probe { public boolean run() throws Throwable { sax().parse(dtd(), new org.xml.sax.helpers.DefaultHandler()); return false; } }
    static final class SaxResolver implements Probe { public boolean run() throws Throwable { org.xml.sax.XMLReader r = sax().getXMLReader(); r.setEntityResolver(new Resolver()); r.parse(new org.xml.sax.InputSource(dtd())); return false; } }
    private static final class Resolver implements org.xml.sax.EntityResolver { public org.xml.sax.InputSource resolveEntity(String p, String s) { return new org.xml.sax.InputSource(http()); } }
    static final class Transform implements Probe { public boolean run() throws Throwable { javax.xml.transform.TransformerFactory.newInstance().newTransformer(new javax.xml.transform.stream.StreamSource(http())); return true; } }
    static final class Schema implements Probe { public boolean run() throws Throwable { javax.xml.validation.SchemaFactory.newInstance("http://www.w3.org/2001/XMLSchema").newSchema(new java.net.URL(http())); return true; } }
    static final class Rmi implements Probe { public boolean run() throws Throwable { return java.rmi.Naming.lookup("rmi://[::1]:" + port6 + "/x") != null; } }

    static String http() { return "http://127.0.0.1:" + port + "/x"; }
    private static String slashed(String p) { String s = p.replace('\\', '/'); return s.startsWith("/") ? s : "/" + s; }
    private static javax.xml.parsers.DocumentBuilder dom() throws Exception { return javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder(); }
    private static javax.xml.parsers.SAXParser sax() throws Exception { return javax.xml.parsers.SAXParserFactory.newInstance().newSAXParser(); }
    private static java.io.InputStream dtd() { return new java.io.ByteArrayInputStream(("<!DOCTYPE s SYSTEM \"" + http() + "\"><s/>").getBytes()); }
}
