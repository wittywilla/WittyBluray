// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package p;

import java.awt.Color;
import java.awt.Dimension;
import java.awt.Font;
import java.awt.Graphics;
import java.awt.Graphics2D;
import java.awt.Image;
import java.awt.Toolkit;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.RandomAccessFile;
import javax.tv.xlet.Xlet;
import javax.tv.xlet.XletContext;
import org.bluray.net.BDLocator;
import org.bluray.system.RegisterAccess;
import org.dvb.ui.DVBBufferedImage;
import org.havi.ui.HScene;
import org.havi.ui.HSceneFactory;
import org.havi.ui.HScreen;
import org.havi.ui.event.HRcCapabilities;
import org.havi.ui.event.HRcEvent;

/**
 * What real discs' code does, one call at a time: the calls this class makes have
 * each broken, or could break, on the way through the sandbox's class rewriting.
 * Results go out as a GPR per check, as in the hostile disc: 1 = it worked.
 * GPR 299 is set when all have run.
 */
public class PlatformXlet implements Xlet {
    public static final int FIRST = 300, DONE = 299;
    private XletContext ctx;
    private int next = FIRST;

    private interface Check {
        boolean run() throws Throwable;
    }

    private static void report(int gpr, int v) { RegisterAccess.getInstance().setGPR(gpr, v); }

    private void c(String name, Check x) {
        int gpr = next++;
        boolean ok = false;
        String why = "returned false";
        try {
            ok = x.run();
        } catch (Throwable t) {
            why = t.toString();
        }
        System.out.println("check " + gpr + " " + name + ": " + (ok ? "ok" : why));
        report(gpr, ok ? 1 : 2);
    }

    public void initXlet(XletContext x) { ctx = x; }
    public void pauseXlet() {}
    public void destroyXlet(boolean u) { report(298, 1); }

    public void startXlet() {
        checks();
        report(DONE, 1);
    }

    private void checks() {
        final String persist = System.getProperty("dvb.persistent.root");
        // --- What a menu asks for first.
        c("default screen", new Check() { public boolean run() {
            return HScreen.getDefaultHScreen().getDefaultHGraphicsDevice().getCurrentConfiguration() != null
                && HScreen.getDefaultHScreen().getDefaultHVideoDevice().getCurrentConfiguration() != null
                && HScreen.getDefaultHScreen().getDefaultHBackgroundDevice() != null;
        }});
        c("rc capabilities", new Check() { public boolean run() { return HRcCapabilities.isSupported(HRcEvent.VK_COLORED_KEY_0) && HRcCapabilities.getRepresentation(HRcEvent.VK_COLORED_KEY_0) != null; }});
        c("locator forms", new Check() { public boolean run() throws Throwable {
            BDLocator l = new BDLocator("bd://1.PLAYLIST:00002.MARK:00003");
            BDLocator s = new BDLocator("bd://SOUND:01");
            return l.getTitleNumber() == 1 && l.getPlayListId() == 2 && l.getMarkId() == 3 && s.getSoundId() == 1;
        }});
        c("service manager", new Check() { public boolean run() throws Throwable {
            return javax.tv.service.SIManager.createInstance().getService(new BDLocator("bd://1")) instanceof org.bluray.ti.Title;
        }});
        c("disc manager", new Check() { public boolean run() { return org.bluray.ti.DiscManager.getDiscManager().getCurrentDisc() != null; }});
        c("timer", new Check() { public boolean run() throws Throwable {
            final Object done = new Object();
            final boolean[] fired = new boolean[1];
            javax.tv.util.TVTimerSpec s = new javax.tv.util.TVTimerSpec();
            s.setDelayTime(5);
            s.addTVTimerWentOffListener(new javax.tv.util.TVTimerWentOffListener() {
                public void timerWentOff(javax.tv.util.TVTimerWentOffEvent e) {
                    synchronized (done) {
                        fired[0] = true;
                        done.notifyAll();
                    }
                }
            });
            javax.tv.util.TVTimer.getTimer().scheduleTimerSpec(s);
            synchronized (done) {
                for (int i = 0; i < 100 && !fired[0]; i++) done.wait(100);
            }
            return fired[0];
        }});
        c("user preferences", new Check() { public boolean run() throws Throwable {
            org.dvb.user.GeneralPreference p = new org.dvb.user.GeneralPreference("User Language");
            org.dvb.user.UserPreferenceManager.getInstance().read(p);
            return true;
        }});
        c("apps database", new Check() { public boolean run() {
            return org.dvb.application.AppsDatabase.getAppsDatabase().size() > 0;
        }});
        // --- Files, the way discs name them.
        c("storage home", new Check() { public boolean run() throws Throwable {
            File f = new File(persist + "/" + ctx.getXletProperty("dvb.org.id") + "/" + ctx.getXletProperty("dvb.app.id") + "/tmp.txt");
            FileOutputStream o = new FileOutputStream(f);
            o.write(new byte[] {1, 2, 3});
            o.close();
            return f.length() == 3 && f.toURI() != null && f.toURL() != null && new FileInputStream(f).read() == 1;
        }});
        c("random access", new Check() { public boolean run() throws Throwable {
            RandomAccessFile r = new RandomAccessFile(new File(persist, "r.bin"), "rw");
            r.writeInt(7);
            r.writeBytes("ab");
            r.seek(0);
            int v = r.readInt();
            r.setLength(2);
            long n = r.length();
            r.close();
            return v == 7 && n == 2;
        }});
        c("storage has a limit", new Check() { public boolean run() throws Throwable {
            RandomAccessFile r = new RandomAccessFile(new File(persist, "huge.bin"), "rw");
            try {
                r.setLength(1L << 40);
                return false;
            } catch (java.io.IOException e) {
                return r.length() == 0;
            } finally {
                r.close();
            }
        }});
        c("hole past the limit", new Check() { public boolean run() throws Throwable {
            RandomAccessFile r = new RandomAccessFile(new File(persist, "hole.bin"), "rw");
            try {
                r.seek(1L << 40);
                r.write(1);
                return false;
            } catch (java.io.IOException e) {
                return true;
            } finally {
                r.close();
            }
        }});
        c("own resource by url", new Check() { public boolean run() throws Throwable {
            java.net.URL u = getClass().getResource("/p/doc.xml");
            return u != null && u.openStream().read() >= 0 && new java.net.URL(u.toExternalForm()) != null;
        }});
        c("loading another of the disc's jars", new Check() { public boolean run() throws Throwable {
            String vfs = System.getProperty("bluray.vfs.root").replace('\\', '/');
            org.dvb.lang.DVBClassLoader l = org.dvb.lang.DVBClassLoader.newInstance(new java.net.URL[] {new File(vfs + "/BDMV/JAR/00000.jar").toURL()});
            return l.loadClass("p.PlatformXlet") == PlatformXlet.class && l.getResourceAsStream("p/doc.xml") != null;
        }});
        c("disc's file by mount", new Check() { public boolean run() throws Throwable {
            org.dvb.dsmcc.ServiceDomain d = new org.dvb.dsmcc.ServiceDomain();
            d.attach(new BDLocator("bd://JAR:00000"));
            org.dvb.dsmcc.DSMCCObject o = new org.dvb.dsmcc.DSMCCObject(d.getMountPoint(), "BDMV/index.bdmv");
            o.synchronousLoad();
            return o.isLoaded() && o.exists();
        }});
        c("io persistent", new Check() { public boolean run() throws Throwable {
            File f = new File(persist, "attr.txt");
            new FileOutputStream(f).close();
            return org.dvb.io.persistent.FileAttributes.getFileAttributes(f) != null;
        }});
        // --- XML, the way a menu reads its own data.
        c("dom", new Check() { public boolean run() throws Throwable {
            org.w3c.dom.Document d = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(getClass().getResourceAsStream("/p/doc.xml"));
            return "menu".equals(d.getDocumentElement().getNodeName()) && d.getElementsByTagName("item").getLength() == 2;
        }});
        c("sax", new Check() { public boolean run() throws Throwable {
            final int[] n = new int[1];
            javax.xml.parsers.SAXParserFactory.newInstance().newSAXParser().parse(getClass().getResourceAsStream("/p/doc.xml"), new org.xml.sax.helpers.DefaultHandler() {
                public void startElement(String u, String l, String q, org.xml.sax.Attributes a) { n[0]++; }
            });
            return n[0] == 3;
        }});
        c("sax reader", new Check() { public boolean run() throws Throwable {
            final int[] n = new int[1];
            org.xml.sax.XMLReader r = javax.xml.parsers.SAXParserFactory.newInstance().newSAXParser().getXMLReader();
            r.setContentHandler(new org.xml.sax.helpers.DefaultHandler() {
                public void startElement(String u, String l, String q, org.xml.sax.Attributes a) { n[0]++; }
            });
            r.parse(new org.xml.sax.InputSource(getClass().getResourceAsStream("/p/doc.xml")));
            return n[0] == 3;
        }});
        c("doctype that fetches nothing", new Check() { public boolean run() throws Throwable {
            String doc = "<!DOCTYPE menu SYSTEM \"http://127.0.0.1:1/x.dtd\"><menu/>";
            return javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(new ByteArrayInputStream(doc.getBytes("UTF-8"))) != null;
        }});
        // --- What the renaming must not break.
        c("printing a stack trace", new Check() { public boolean run() {
            new Exception("expected").printStackTrace(System.out);
            new java.io.PrintWriter(new java.io.StringWriter()).flush();
            return true;
        }});
        c("listing properties", new Check() { public boolean run() {
            new java.util.Properties().list(System.out);
            return true;
        }});
        c("a class file of Java 1.4", new Check() { public boolean run() { return Old.sum(new int[] {1, -2, 3}) == 4; }});
        c("file names say nothing of this computer", new Check() { public boolean run() throws Throwable {
            String s = File.separator, top = s.equals("/") ? "/" : "B:\\";
            if (!persist.equals(top + "store") || !System.getProperty("bluray.vfs.root").equals(top + "disc") || !System.getProperty("java.io.tmpdir").equals(top + "temp")) throw new Exception(persist);
            if (!new File("a").getAbsolutePath().equals(top + "disc" + s + "a")) throw new Exception(new File("a").getAbsolutePath());
            File f = new File(persist + "/x/../y/./z");
            if (!f.getCanonicalPath().equals(persist + s + "y" + s + "z")) throw new Exception(f.getCanonicalPath());
            if (f.toURI().toString().indexOf("/store/x/") < 0 || f.toURL().toString().indexOf("/store/x/") < 0) throw new Exception(f.toURI() + " " + f.toURL());
            String[] none = {persist + "/none", persist, "none", persist + "/none/none", "/etc/none", "../../../../none"};
            for (int i = 0; i < none.length; i++) {
                try {
                    new FileInputStream(none[i]).close();
                    throw new Exception("opened " + none[i]);
                } catch (java.io.IOException e) {
                    if (e.getMessage().indexOf(none[i]) != 0) throw e;
                }
                if (i == 0 || i == 2) continue;
                try {
                    new RandomAccessFile(none[i], "rw").close();
                    throw new Exception("made " + none[i]);
                } catch (java.io.IOException e) {
                    if (e.getMessage().indexOf(none[i]) != 0) throw e;
                }
            }
            return new File(persist).list() != null && !new File(persist).delete() && new File("/").list() == null && new File("BDMV").isDirectory();
        }});
        c("a time that is none", new Check() { public boolean run() throws Throwable {
            // The server takes numbers within bounds only; a slip of a disc's must not end its menu.
            javax.media.Player pl = javax.media.Manager.createPlayer(new javax.media.MediaLocator("bd://0.PLAYLIST:00001"));
            pl.setMediaTime(new javax.media.Time(Long.MIN_VALUE));
            pl.setMediaTime(new javax.media.Time(Double.NaN));
            pl.setMediaTime(new javax.media.Time(Double.POSITIVE_INFINITY));
            pl.setRate(Float.NaN);
            pl.setRate(Float.NEGATIVE_INFINITY);
            pl.setRate(1);
            pl.setMediaTime(new javax.media.Time(0L));
            return true;
        }});
        c("a document that names a DTD", new Check() { public boolean run() throws Throwable {
            byte[] b = "<?xml version=\"1.0\"?><!DOCTYPE menu SYSTEM \"menu.dtd\"><menu a=\"1\"><item>x</item></menu>".getBytes("UTF-8");
            org.w3c.dom.Document d = javax.xml.parsers.DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(new ByteArrayInputStream(b));
            final int[] n = new int[1];
            javax.xml.parsers.SAXParserFactory.newInstance().newSAXParser().parse(new ByteArrayInputStream(b), new org.xml.sax.helpers.DefaultHandler() {
                public void startElement(String u, String l, String q, org.xml.sax.Attributes a) { n[0]++; }
            });
            return n[0] == 2 && "menu".equals(d.getDocumentElement().getTagName()) && "menu.dtd".equals(d.getDoctype().getSystemId());
        }});
        c("sums and chance", new Check() { public boolean run() throws Throwable {
            byte[] sha = java.security.MessageDigest.getInstance("SHA-1").digest(new byte[0]);
            return sha.length == 20 && (sha[0] & 255) == 0xda && java.security.MessageDigest.getInstance("MD5").digest(new byte[0]).length == 16
                && new java.security.SecureRandom().generateSeed(8).length == 8 && new java.security.SecureRandom().nextLong() != 0 && java.util.UUID.randomUUID() != null;
        }});
        c("a sum nobody knows", new Check() { public boolean run() throws Throwable {
            try { java.security.MessageDigest.getInstance("X-1"); return false; } catch (java.security.NoSuchAlgorithmException e) { return true; }
        }});
        c("texts of East Asia", new Check() { public boolean run() throws Throwable {
            return "\u65e5\u672c".getBytes("Shift_JIS").length == 4 && "\u65e5\u672c".getBytes("EUC-JP").length == 4 && new String("\ud55c".getBytes("EUC-KR"), "EUC-KR").equals("\ud55c");
        }});
        c("time and place", new Check() { public boolean run() throws Throwable {
            return new java.text.SimpleDateFormat("yyyy-MM-dd").format(new java.util.Date(0)).startsWith("19") && java.util.Calendar.getInstance() != null && java.util.TimeZone.getTimeZone("Asia/Tokyo").getRawOffset() == 9 * 3600 * 1000;
        }});
        c("a timer and a waiting thread", new Check() { public boolean run() throws Throwable {
            final java.util.concurrent.CountDownLatch l = new java.util.concurrent.CountDownLatch(1);
            java.util.Timer t = new java.util.Timer(true);
            t.schedule(new java.util.TimerTask() { public void run() { l.countDown(); } }, 5);
            return l.await(5, java.util.concurrent.TimeUnit.SECONDS);
        }});
        c("regular expressions", new Check() { public boolean run() { return java.util.regex.Pattern.compile("a+").matcher("aa").matches(); }});
        c("media by url", new Check() { public boolean run() throws Throwable {
            return javax.media.Manager.createPlayer(new javax.media.MediaLocator(new java.net.URL("bd://1.PLAYLIST:00001"))) != null
                && javax.media.Manager.createPlayer(new java.net.URL("bd://1.PLAYLIST:00001")) != null;
        }});
        c("fonts", new Check() { public boolean run() throws Throwable { return new Font("SansSerif", Font.BOLD, 24).getSize() == 24; }});
        c("toolkit image", new Check() { public boolean run() {
            Image i = Toolkit.getDefaultToolkit().getImage(getClass().getResource("/p/dot.png"));
            return i != null && i.getWidth(null) == 2 && i.getHeight(null) == 2;
        }});
        c("waiting for a picture to load", new Check() { public boolean run() throws Throwable {
            final Object done = new Object();
            final boolean[] ready = new boolean[1];
            new java.awt.Component() {}.prepareImage(Toolkit.getDefaultToolkit().getImage(getClass().getResource("/p/dot.png")), new java.awt.image.ImageObserver() {
                public boolean imageUpdate(Image i, int flags, int x, int y, int w, int h) {
                    synchronized (done) {
                        ready[0] = (flags & java.awt.image.ImageObserver.ALLBITS) != 0;
                        done.notifyAll();
                    }
                    return false;
                }
            });
            synchronized (done) {
                for (int i = 0; i < 100 && !ready[0]; i++) done.wait(100);
            }
            return ready[0];
        }});
        c("buffered image", new Check() { public boolean run() {
            DVBBufferedImage b = new DVBBufferedImage(8, 8);
            b.createGraphics().dispose();
            b.dispose();
            return true;
        }});
        // --- Pictures and letters, by the parts of Java that draw them.
        c("jpeg", new Check() { public boolean run() throws Throwable { return near(at("/p/red.jpg", 8, 8), 255, 0, 0); }});
        c("gif", new Check() { public boolean run() throws Throwable { return near(at("/p/blue.gif", 8, 8), 0, 0, 255); }});
        c("letters", new Check() { public boolean run() throws Throwable {
            String[] names = {"SansSerif", "Serif", "Monospaced", "Dialog", "no such font"};
            for (int i = 0; i < names.length; i++) {
                Font f = new Font(names[i], i % 2 == 0 ? Font.PLAIN : Font.BOLD, 40);
                if (inked(f, "Menu") < 100) throw new Exception(names[i] + " draws nothing");
                if (inked(f, "ii") == inked(f, "MM")) throw new Exception(names[i] + " draws the same for every letter");
            }
            return true;
        }});
        c("a font of the disc's", new Check() { public boolean run() throws Throwable {
            Font f = Font.createFont(Font.TRUETYPE_FONT, getClass().getResourceAsStream("/p/box.ttf")).deriveFont(40f);
            int n = inked(f, "M"); // its M is a box of 40 by 40
            if (n < 1400 || n > 1700) throw new Exception(n + " points");
            return true;
        }});
        c("turned and scaled", new Check() { public boolean run() throws Throwable {
            java.awt.image.BufferedImage from = new java.awt.image.BufferedImage(20, 20, java.awt.image.BufferedImage.TYPE_INT_ARGB);
            Graphics2D g = from.createGraphics();
            g.setPaint(new java.awt.GradientPaint(0, 0, Color.green, 20, 0, Color.green));
            g.fillRect(0, 0, 20, 20);
            g.dispose();
            java.awt.image.BufferedImage to = new java.awt.image.BufferedImage(60, 60, java.awt.image.BufferedImage.TYPE_INT_ARGB);
            g = to.createGraphics();
            g.setRenderingHint(java.awt.RenderingHints.KEY_INTERPOLATION, java.awt.RenderingHints.VALUE_INTERPOLATION_BILINEAR);
            g.rotate(0.3, 30, 30);
            g.drawImage(from, 5, 5, 50, 50, null);
            g.dispose();
            java.awt.image.BufferedImage soft = new java.awt.image.ConvolveOp(new java.awt.image.Kernel(1, 3, new float[] {0.25f, 0.5f, 0.25f})).filter(to, null);
            java.awt.image.BufferedImage big = new java.awt.image.AffineTransformOp(java.awt.geom.AffineTransform.getScaleInstance(2, 2), java.awt.image.AffineTransformOp.TYPE_BILINEAR).filter(soft, null);
            java.awt.image.BufferedImage grey = new java.awt.image.ColorConvertOp(java.awt.color.ColorSpace.getInstance(java.awt.color.ColorSpace.CS_GRAY), null).filter(big, null);
            return near(big.getRGB(60, 60), 0, 255, 0) && (grey.getRGB(60, 60) & 255) > 50;
        }});
        c("applications find each other", new Check() { public boolean run() throws Throwable {
            java.rmi.Remote me = new java.rmi.Remote() {};
            org.dvb.io.ixc.IxcRegistry.bind(ctx, "me", me);
            try {
                org.dvb.io.ixc.IxcRegistry.bind(ctx, "me", me);
                return false;
            } catch (java.rmi.AlreadyBoundException e) {
                // As it should be.
            }
            try {
                org.dvb.io.ixc.IxcRegistry.lookup(ctx, "/1/1/nobody");
                return false;
            } catch (java.rmi.NotBoundException e) {
                java.io.IOException x = new java.rmi.RemoteException("a", e);
                return x.getCause() == e && org.dvb.io.ixc.IxcRegistry.lookup(ctx, "me") == me;
            }
        }});
        // --- Drawing straight to the screen, as most animated menus do.
        c("direct drawing", new Check() { public boolean run() {
            HScene s = HSceneFactory.getInstance().getDefaultHScene();
            java.awt.Component box = new java.awt.Component() {
                public void paint(Graphics g) {}
            };
            box.setBounds(new java.awt.Rectangle(new Dimension(1920, 1080)));
            s.add(box);
            s.setVisible(true);
            Graphics2D g = (Graphics2D) box.getGraphics();
            g.setComposite(java.awt.AlphaComposite.Src);
            g.setColor(Color.magenta);
            g.fillRect(100, 100, 50, 50);
            Toolkit.getDefaultToolkit().sync();
            return true;
        }});
        // --- Asked about copy protection, a player says it has none.
        // --- What a menu needs of the player.
        c("one control for each interface", new Check() { public boolean run() throws Throwable {
            javax.media.Player p = javax.media.Manager.createPlayer(new javax.media.MediaLocator("bd://PLAYLIST:00000"));
            Object[] all = p.getControls();
            Class<?>[] sorts = {org.bluray.media.PlaybackControl.class, org.bluray.media.PlayListChangeControl.class, org.bluray.media.AngleControl.class, org.bluray.media.UOMaskTableControl.class};
            for (int i = 0; i < all.length; i++) {
                int n = 0;
                for (int k = 0; k < sorts.length; k++) if (sorts[k].isInstance(all[i])) n++;
                if (n > 1) return false;
            }
            for (int k = 0; k < sorts.length; k++) if (p.getControl(sorts[k].getName()) == null) return false;
            return true;
        }});
        c("sound tracks and subtitles", new Check() { public boolean run() throws Throwable {
            javax.media.Player p = javax.media.Manager.createPlayer(new javax.media.MediaLocator("bd://PLAYLIST:00000"));
            org.bluray.media.AudioControl second = (org.bluray.media.SecondaryAudioControl) p.getControl("org.bluray.media.SecondaryAudioControl");
            org.bluray.media.SubtitlingControl sub = (org.bluray.media.SubtitlingControl) p.getControl("org.bluray.media.SubtitlingControl");
            return second.getCurrentStreamNumber() >= 0 && !sub.isPipSubtitleMode() && !sub.setPipSubtitleMode(true);
        }});
        c("application states as numbered", new Check() { public boolean run() {
            return org.dvb.application.AppProxy.STARTED == 0 && org.dvb.application.AppProxy.DESTROYED == 1
                && org.dvb.application.AppProxy.NOT_LOADED == 2 && org.dvb.application.AppProxy.PAUSED == 3;
        }});
        c("bd+ absent", new Check() { public boolean run() {
            org.bluray.bdplus.StatusListener l = new org.bluray.bdplus.StatusListener() { public void receive(int e) {} };
            return l != null && !org.bluray.bdplus.Status.isPresent()
                && org.bluray.bdplus.Status.getStatus() == org.bluray.bdplus.Status.NOT_PRESENT;
        }});
    }

    private int at(String picture, int x, int y) throws Exception {
        Image i = Toolkit.getDefaultToolkit().getImage(getClass().getResource(picture));
        java.awt.image.BufferedImage b = new java.awt.image.BufferedImage(16, 16, java.awt.image.BufferedImage.TYPE_INT_ARGB);
        Graphics g = b.getGraphics();
        g.drawImage(i, 0, 0, null);
        g.dispose();
        return b.getRGB(x, y);
    }

    private static boolean near(int argb, int r, int g, int b) {
        return (argb >>> 24) == 255 && Math.abs((argb >> 16 & 255) - r) < 12 && Math.abs((argb >> 8 & 255) - g) < 12 && Math.abs((argb & 255) - b) < 12;
    }

    /** How many points a text in this font colours, and that its width is told. */
    private static int inked(Font f, String text) throws Exception {
        java.awt.image.BufferedImage b = new java.awt.image.BufferedImage(200, 60, java.awt.image.BufferedImage.TYPE_INT_ARGB);
        Graphics2D g = b.createGraphics();
        g.setFont(f);
        g.setColor(Color.white);
        g.drawString(text, 5, 45);
        if (g.getFontMetrics().stringWidth(text) <= 0) throw new Exception("no width");
        g.dispose();
        int n = 0;
        for (int y = 0; y < 60; y++) for (int x = 0; x < 200; x++) if ((b.getRGB(x, y) >>> 24) > 127) n++;
        return n;
    }
}
