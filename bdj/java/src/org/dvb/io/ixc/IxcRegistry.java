// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.dvb.io.ixc;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Applications on one disc sharing objects: each binds under its own organisation and application ids, and finds others by /org/app/name. */
public class IxcRegistry {
    private static final Map<String, witty.shim.rmi.Remote> reg = new HashMap<String, witty.shim.rmi.Remote>();

    /** Who bound each name: what an application bound goes when it has ended. */
    private static final Map<String, witty.bdj.Apps.App> by = new HashMap<String, witty.bdj.Apps.App>();

    private IxcRegistry() {}
    private static void forget(String k) {
        witty.bdj.Apps.App a = by.get(k);
        if (a != null && a.ended()) {
            reg.remove(k);
            by.remove(k);
        }
    }
    private static String hex(Object o) {
        String s = String.valueOf(o).toLowerCase();
        try { return Long.toHexString(Long.parseLong(s, 16)); } catch (NumberFormatException e) { return s; }
    }
    private static String owner(javax.tv.xlet.XletContext c) {
        if (c == null) return "0/0";
        return hex(c.getXletProperty("dvb.org.id")) + "/" + hex(c.getXletProperty("dvb.app.id"));
    }
    public static synchronized void bind(javax.tv.xlet.XletContext c, String n, witty.shim.rmi.Remote o) throws witty.shim.rmi.AlreadyBoundException {
        if (n == null || o == null) throw new NullPointerException();
        String k = owner(c) + "/" + n;
        forget(k);
        if (reg.containsKey(k)) throw new witty.shim.rmi.AlreadyBoundException(n);
        reg.put(k, o);
        by.put(k, witty.bdj.Apps.owner());
    }
    public static synchronized void rebind(javax.tv.xlet.XletContext c, String n, witty.shim.rmi.Remote o) {
        if (n == null || o == null) throw new NullPointerException();
        reg.put(owner(c) + "/" + n, o);
        by.put(owner(c) + "/" + n, witty.bdj.Apps.owner());
    }
    public static synchronized void unbind(javax.tv.xlet.XletContext c, String n) throws witty.shim.rmi.NotBoundException {
        if (reg.remove(owner(c) + "/" + n) == null) throw new witty.shim.rmi.NotBoundException(n);
    }
    public static synchronized witty.shim.rmi.Remote lookup(javax.tv.xlet.XletContext c, String path) throws witty.shim.rmi.NotBoundException {
        if (path == null) throw new NullPointerException();
        String p = path;
        while (p.startsWith("/")) p = p.substring(1);
        String[] parts = p.split("/", 3);
        witty.shim.rmi.Remote r = null;
        if (parts.length == 3) r = reg.get(hex(parts[0]) + "/" + hex(parts[1]) + "/" + parts[2]);
        if (r == null) r = reg.get(owner(c) + "/" + p);
        if (r == null) { // a bare name another application bound
            for (Map.Entry<String, witty.shim.rmi.Remote> e : reg.entrySet()) {
                String k = e.getKey();
                int i = k.indexOf('/', k.indexOf('/') + 1);
                if (k.substring(i + 1).equals(p)) {
                    r = e.getValue();
                    break;
                }
            }
        }
        if (r == null) throw new witty.shim.rmi.NotBoundException(path);
        witty.bdj.Apps.App from = null;
        for (Map.Entry<String, witty.shim.rmi.Remote> e : reg.entrySet()) if (e.getValue() == r) from = by.get(e.getKey());
        return witty.bdj.Stubs.forCaller(r, from, c);
    }
    public static synchronized String[] list(javax.tv.xlet.XletContext c) {
        String mine = owner(c) + "/";
        List<String> o = new ArrayList<String>();
        for (String k : reg.keySet()) if (k.startsWith(mine)) o.add(k.substring(mine.length()));
        return o.toArray(new String[o.size()]);
    }
}
