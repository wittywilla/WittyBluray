// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim;

import java.awt.Component;
import witty.bdj.Apps;
import witty.bdj.DiscLoader;

/** The targets of the calls ClassPatch rewrites. */
public final class Patch {
    private Patch() {}
    private static Loader loader;

    static synchronized Loader loader() {
        if (loader == null) loader = new Loader(Apps.loader);
        return loader;
    }
    public static URL getResource(Class<?> c, String name) {
        String n = name;
        if (n.startsWith("/")) n = n.substring(1);
        else {
            String pkg = c.getName();
            int d = pkg.lastIndexOf('.');
            if (d > 0) n = pkg.substring(0, d).replace('.', '/') + "/" + n;
        }
        return Apps.loader.read(n) == null ? null : new URL(Apps.loader, n);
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
    public static Loader getClassLoader(Class<?> c) { return c.getClassLoader() instanceof DiscLoader ? loader() : null; }
    public static Loader getContextClassLoader(Thread t) { return loader(); }
    public static Toolkit getToolkit(Component c) { return Toolkit.getDefaultToolkit(); }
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
