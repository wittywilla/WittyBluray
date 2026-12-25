// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim;

import java.awt.Component;
import witty.bdj.Apps;
import witty.bdj.DiscLoader;

/** The targets of the calls ClassPatch rewrites. */
public final class Patch {
    private Patch() {}

    private static synchronized Loader view(DiscLoader l) {
        if (l.view == null) l.view = new Loader(l);
        return (Loader) l.view;
    }
    static Loader loader() { return view(Apps.loader()); }
    private static DiscLoader of(Class<?> c) {
        return c.getClassLoader() instanceof DiscLoader ? (DiscLoader) c.getClassLoader() : Apps.loader();
    }
    public static URL getResource(Class<?> c, String name) {
        String n = name;
        if (n.startsWith("/")) n = n.substring(1);
        else {
            String pkg = c.getName();
            int d = pkg.lastIndexOf('.');
            if (d > 0) n = pkg.substring(0, d).replace('.', '/') + "/" + n;
        }
        DiscLoader l = of(c);
        return l.read(n) == null ? null : new URL(l, n);
    }
    /** Class.newInstance, for the classes a disc may link and its own. */
    public static Object newInstance(Class<?> c) throws InstantiationException, IllegalAccessException {
        if (!DiscLoader.mayMake(c)) throw new IllegalAccessException(c.getName() + " is not available to disc applications");
        boolean own = c.getClassLoader() instanceof DiscLoader;
        java.lang.reflect.Constructor<?> k;
        try {
            k = own ? c.getDeclaredConstructor() : c.getConstructor();
        } catch (NoSuchMethodException e) {
            throw new InstantiationException(c.getName());
        }
        // A disc's classes make each other's objects within their packages, which this class is outside of.
        if (own) k.setAccessible(true);
        try {
            return k.newInstance();
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw Patch.<RuntimeException>as(e.getCause());
        }
    }
    /** What a constructor threw comes out as it was, as Class.newInstance has it. */
    @SuppressWarnings("unchecked")
    private static <T extends Throwable> T as(Throwable t) throws T { throw (T) t; }
    public static Loader getClassLoader(Class<?> c) { return c.getClassLoader() instanceof DiscLoader ? view((DiscLoader) c.getClassLoader()) : null; }
    public static Loader getContextClassLoader(Thread t) { return loader(); }
    public static Toolkit getToolkit(Component c) { return Toolkit.getDefaultToolkit(); }
    /** Component.requestFocus: a disc's plain component gets the keys too, though no window stands behind it. */
    public static void requestFocus(Component c) {
        c.requestFocus();
        org.havi.ui.HComponent.focusPlain(c);
    }
    public static boolean prepareImage(Object c, java.awt.Image i, java.awt.image.ImageObserver o) { return Toolkit.getDefaultToolkit().prepareImage(i, -1, -1, o); }
    public static boolean prepareImage(Object c, java.awt.Image i, int w, int h, java.awt.image.ImageObserver o) { return Toolkit.getDefaultToolkit().prepareImage(i, w, h, o); }
    public static void printStackTrace(Object t, PrintStream s) { if (t instanceof Throwable) ((Throwable) t).printStackTrace(s); }
    public static void printStackTrace(Object t, PrintWriter w) { if (t instanceof Throwable) ((Throwable) t).printStackTrace(w); }
    public static void list(Object o, PrintStream s) {
        if (o instanceof java.util.Properties) ((java.util.Properties) o).list(s);
        else if (o instanceof java.awt.Component) ((java.awt.Component) o).list(s);
    }
    public static void list(Object o, PrintWriter w) {
        if (o instanceof java.util.Properties) ((java.util.Properties) o).list(w);
        else if (o instanceof java.awt.Component) ((java.awt.Component) o).list(w);
    }
}
