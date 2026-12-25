// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.io.BufferedOutputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CopyOnWriteArrayList;

/**
 * The link to the server: the only thing writing to the real standard output.
 * Messages each way are a line of space-separated words; a frame adds raw pixels.
 * The server is the player: it owns the registers, the video and the viewer.
 */
public final class Host {
    private Host() {}

    private static DataOutputStream out;
    public static final int[] PSR = new int[128];
    public static final int[] GPR = new int[4096];
    private static final List<Listener> listeners = new CopyOnWriteArrayList<Listener>();
    /** Where the disc's files, its storage and its temporary area are. A disc's code is told the names below instead. */
    static String vfsRoot = "", persistRoot = "", tempRoot = "";
    private static final String TOP = File.separatorChar == '\\' ? "B:\\" : "/";
    /** What a disc's code calls them: names of ours, that say nothing of this computer. */
    public static final String DISC = TOP + "disc", STORE = TOP + "store", TEMP = TOP + "temp";
    public static int width = 1920, height = 1080;
    public static long started = java.lang.System.currentTimeMillis();

    /** Something that wants to hear what the server says. */
    public interface Listener {
        void onMessage(String[] words);
    }

    public static void listen(Listener l) { listeners.add(l); }

    static void open(java.io.OutputStream o) { out = new DataOutputStream(new BufferedOutputStream(o, 1 << 16)); }

    public static void send(String line) {
        synchronized (Host.class) {
            try {
                out.write(line.getBytes(StandardCharsets.UTF_8));
                out.write('\n');
                out.flush();
            } catch (IOException e) {
                java.lang.System.exit(0); // the server has gone
            }
        }
    }

    /** One changed rectangle of the graphics plane, as big-endian ARGB. */
    public static void sendFrame(int x, int y, int w, int h, int[] argb, int off, int stride) {
        synchronized (Host.class) {
            try {
                out.write(("frame " + x + " " + y + " " + w + " " + h + "\n").getBytes(StandardCharsets.UTF_8));
                for (int j = 0; j < h; j++) {
                    int o = off + j * stride;
                    for (int i = 0; i < w; i++) out.writeInt(argb[o + i]);
                }
                out.flush();
            } catch (IOException e) {
                java.lang.System.exit(0);
            }
        }
    }

    public static void log(String s) { send("log " + line(s)); }

    /** One line, of a length the server takes. */
    private static String line(String s) {
        if (s.length() > 2000) s = s.substring(0, 2000);
        return s.replace('\n', ' ').replace('\r', ' ');
    }

    /** A number the server takes: a disc may ask for a time or speed that is none. */
    static double within(double v, double low, double high) { return v >= low ? Math.min(v, high) : low; }

    /** The file behind a name a disc's code used, or null: its own areas are all there is. Links don't lead out. */
    public static File real(String path, boolean write) throws IOException {
        String p = path.replace(File.separatorChar, '/');
        String top = TOP.replace(File.separatorChar, '/');
        if (p.startsWith(top)) p = p.substring(top.length());
        else if (p.startsWith("/")) p = p.substring(1);
        else p = "disc/" + p;
        java.util.LinkedList<String> parts = new java.util.LinkedList<String>();
        for (String s : p.split("/")) {
            if (s.length() == 0 || s.equals(".")) continue;
            if (!s.equals("..")) parts.add(s);
            else if (parts.isEmpty()) return null;
            else parts.removeLast();
        }
        if (parts.isEmpty()) return null;
        String area = parts.removeFirst();
        String root = area.equals("store") ? persistRoot : area.equals("temp") ? tempRoot : area.equals("disc") && !write ? vfsRoot : null;
        if (root == null) return null;
        File f = new File(root);
        for (String s : parts) f = new File(f, s);
        String c = f.getCanonicalPath();
        return c.equals(root) || c.startsWith(root + File.separator) ? f : null;
    }

    /** The area a real file is in. */
    public static File area(File f) {
        for (String r : new String[] {persistRoot, tempRoot, vfsRoot}) if (f.getPath().equals(r) || f.getPath().startsWith(r + File.separator)) return new File(r);
        return null;
    }

    /** What the disc's storage and temporary area hold. */
    public static long stored() { return size(new File(persistRoot), 0) + size(new File(tempRoot), 0); }

    private static long size(File f, int depth) {
        if (f.isFile()) return f.length();
        File[] all = depth > 32 ? null : f.listFiles();
        long t = 0;
        if (all != null) for (File x : all) t += size(x, depth + 1);
        return t;
    }

    static void dispatch(String[] w) {
        if (w[0].equals("psr")) {
            PSR[Integer.parseInt(w[1]) & 127] = (int) Long.parseLong(w[2]);
        } else if (w[0].equals("gpr")) {
            GPR[Integer.parseInt(w[1]) & 4095] = (int) Long.parseLong(w[2]);
        }
        for (Listener l : listeners) {
            try {
                l.onMessage(w);
            } catch (Throwable t) {
                log("listener: " + t);
            }
        }
    }

    public static void setPSR(int n, int v) {
        PSR[n & 127] = v;
        send("psr " + (n & 127) + " " + (v & 0xffffffffL));
    }

    public static void setGPR(int n, int v) {
        GPR[n & 4095] = v;
        send("gpr " + (n & 4095) + " " + (v & 0xffffffffL));
    }
}
