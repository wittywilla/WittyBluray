// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim;

import java.io.IOException;
import witty.bdj.Host;

/** java.io.File for disc code: the same calls, confined to the disc's own areas. */
public class File implements java.io.Serializable, Comparable<File> {
    public static final char separatorChar = java.io.File.separatorChar;
    public static final String separator = java.io.File.separator;
    public static final char pathSeparatorChar = java.io.File.pathSeparatorChar;
    public static final String pathSeparator = java.io.File.pathSeparator;
    private final java.io.File f;

    public File(String path) { f = new java.io.File(path); }
    public File(String parent, String child) { f = new java.io.File(parent, child); }
    public File(File parent, String child) { f = new java.io.File(parent == null ? null : parent.f, child); }
    private File(java.io.File r) { f = r; }

    /** The file itself, to look at; null when it isn't the disc's to see. */
    private java.io.File r() { try { return Roots.resolve(f.getPath(), false); } catch (IOException e) { return null; } }
    /** The same, to change. */
    private java.io.File w() { try { return Roots.resolve(f.getPath(), true); } catch (IOException e) { return null; } }
    public String getName() { return f.getName(); }
    public String getPath() { return f.getPath(); }
    public String getParent() { return f.getParent(); }
    public File getParentFile() { java.io.File p = f.getParentFile(); return p == null ? null : new File(p); }
    public boolean isAbsolute() { return f.isAbsolute(); }
    public String getAbsolutePath() { return Roots.full(f.getPath()); }
    public File getAbsoluteFile() { return new File(getAbsolutePath()); }
    public String getCanonicalPath() throws IOException {
        java.util.LinkedList<String> parts = new java.util.LinkedList<String>();
        String s = java.util.regex.Pattern.quote(separator);
        for (String x : getAbsolutePath().split(s)) {
            if (x.equals("..")) { if (parts.size() > 1) parts.removeLast(); }
            else if (!x.equals(".") && (parts.isEmpty() || x.length() > 0)) parts.add(x);
        }
        StringBuilder o = new StringBuilder();
        for (String x : parts) o.append(o.length() == 0 && x == parts.getFirst() ? "" : separator).append(x);
        return o.toString();
    }
    public File getCanonicalFile() throws IOException { return new File(getCanonicalPath()); }
    public boolean exists() { java.io.File r = r(); return r != null && r.exists(); }
    public boolean canRead() { java.io.File r = r(); return r != null && r.canRead(); }
    public boolean canWrite() { java.io.File w = w(); return w != null && w.canWrite(); }
    public boolean isDirectory() { java.io.File r = r(); return r != null && r.isDirectory(); }
    public boolean isFile() { java.io.File r = r(); return r != null && r.isFile(); }
    public boolean isHidden() { java.io.File r = r(); return r != null && r.isHidden(); }
    public long lastModified() { java.io.File r = r(); return r == null ? 0 : r.lastModified(); }
    public long length() { java.io.File r = r(); return r == null ? 0 : r.length(); }
    public boolean createNewFile() throws IOException {
        java.io.File r = Roots.resolve(f.getPath(), true);
        if (r.exists()) return false;
        Roots.open(f.getPath(), true);
        return r.createNewFile();
    }
    public boolean delete() {
        java.io.File w = w();
        if (w == null || isArea(w)) return false;
        long n = w.isFile() ? w.length() : 0;
        boolean d = w.delete();
        if (d) Roots.refund(n);
        return d;
    }
    /** An area itself stays: only what is in it is the disc's. */
    private boolean isArea(java.io.File w) { return w.equals(Host.area(w)); }
    public void deleteOnExit() {}
    public String[] list() { java.io.File r = r(); return r == null ? null : r.list(); }
    public String[] list(FilenameFilter fl) {
        String[] all = list();
        if (all == null || fl == null) return all;
        java.util.ArrayList<String> o = new java.util.ArrayList<String>();
        for (int i = 0; i < all.length; i++) if (fl.accept(this, all[i])) o.add(all[i]);
        return o.toArray(new String[o.size()]);
    }
    public File[] listFiles() {
        String[] all = list();
        if (all == null) return null;
        File[] o = new File[all.length];
        for (int i = 0; i < all.length; i++) o[i] = new File(this, all[i]);
        return o;
    }
    public File[] listFiles(FilenameFilter fl) {
        String[] all = list(fl);
        if (all == null) return null;
        File[] o = new File[all.length];
        for (int i = 0; i < all.length; i++) o[i] = new File(this, all[i]);
        return o;
    }
    public File[] listFiles(FileFilter fl) {
        File[] all = listFiles();
        if (all == null || fl == null) return all;
        java.util.ArrayList<File> o = new java.util.ArrayList<File>();
        for (int i = 0; i < all.length; i++) if (fl.accept(all[i])) o.add(all[i]);
        return o.toArray(new File[o.size()]);
    }
    public boolean mkdir() { java.io.File w = w(); return w != null && w.mkdir(); }
    public boolean mkdirs() { java.io.File w = w(); return w != null && w.mkdirs(); }
    public boolean renameTo(File to) {
        java.io.File w = w(), t = to.w();
        return w != null && t != null && !isArea(w) && w.renameTo(t);
    }
    public boolean setLastModified(long t) { java.io.File w = w(); return w != null && w.setLastModified(t); }
    public boolean setReadOnly() { java.io.File w = w(); return w != null && !isArea(w) && w.setReadOnly(); }
    public URL toURL() throws java.net.MalformedURLException { return new URL("file:" + getAbsolutePath().replace('\\', '/')); }
    public java.net.URI toURI() { try { return new java.net.URI("file", null, "/" + getAbsolutePath().replace('\\', '/').replaceFirst("^/+", ""), null); } catch (java.net.URISyntaxException e) { throw new Error(e); } }
    public int compareTo(File o) { return f.compareTo(o.f); }
    public boolean equals(Object o) { return o instanceof File && f.equals(((File) o).f); }
    public int hashCode() { return f.hashCode(); }
    public String toString() { return f.toString(); }
}
