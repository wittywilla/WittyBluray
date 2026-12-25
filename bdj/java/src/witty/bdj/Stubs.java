// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

/**
 * The stand-in one application gets for an object another one shares (org.dvb.io.ixc). Each application has its own
 * classes, so what is shared can't be handed over as it is: the caller gets an object of its own that has the same
 * remote methods and passes each call on, run as the application that shared it. A disc's code never reaches the
 * means of making one.
 */
public final class Stubs {
    private Stubs() {}

    /** As long as a call may take, so that two applications waiting for each other come apart. */
    private static final long WAIT_MS = 10000;

    /** Sees what the caller's loader sees, and what the class of a stand-in itself needs, which no disc's loader gives. */
    private static final class Maker extends ClassLoader {
        Maker(ClassLoader of) { super(of); }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            if (name.startsWith("java.")) return Stubs.class.getClassLoader().loadClass(name);
            return getParent().loadClass(name);
        }
    }

    /** `target` as the application asking may use it; `from` is the application that shared it. */
    public static witty.shim.rmi.Remote forCaller(witty.shim.rmi.Remote target, Apps.App from, javax.tv.xlet.XletContext asking) {
        // The context says who asks: the thread may be one that belongs to no application.
        return stub(target, from, Apps.loaderFor(asking));
    }

    private static witty.shim.rmi.Remote stub(final witty.shim.rmi.Remote target, final Apps.App from, final DiscLoader to) {
        if (target == null || !(target.getClass().getClassLoader() instanceof DiscLoader) || target.getClass().getClassLoader() == to) return target;
        final Set<Class<?>> theirs = new LinkedHashSet<Class<?>>();
        for (Class<?> c = target.getClass(); c != null; c = c.getSuperclass()) remotes(c.getInterfaces(), theirs);
        List<Class<?>> ours = new ArrayList<Class<?>>();
        for (Class<?> i : theirs) {
            try {
                Class<?> mine = to.loadClass(i.getName());
                if (mine.isInterface() && Modifier.isPublic(mine.getModifiers()) && witty.shim.rmi.Remote.class.isAssignableFrom(mine)) ours.add(mine);
            } catch (ClassNotFoundException e) {
                // The caller has no such interface, so it can't ask for it either.
            }
        }
        if (ours.isEmpty()) return target;
        InvocationHandler pass = new InvocationHandler() {
            public Object invoke(Object self, Method m, Object[] args) throws Throwable {
                if (m.getDeclaringClass() == Object.class) {
                    if (m.getName().equals("equals")) return self == args[0];
                    if (m.getName().equals("hashCode")) return java.lang.System.identityHashCode(self);
                    return "stub of " + target.getClass().getName();
                }
                Method real = find(theirs, m);
                if (real == null) throw new witty.shim.rmi.RemoteException("no such method: " + m.getName());
                Object[] given = args == null ? new Object[0] : args.clone();
                for (int i = 0; i < given.length; i++) {
                    if (given[i] instanceof witty.shim.rmi.Remote) given[i] = stub((witty.shim.rmi.Remote) given[i], Apps.owner(), (DiscLoader) target.getClass().getClassLoader());
                }
                Object back = call(target, from, real, given);
                return back instanceof witty.shim.rmi.Remote ? stub((witty.shim.rmi.Remote) back, from, to) : back;
            }
        };
        return (witty.shim.rmi.Remote) Proxy.newProxyInstance(new Maker(to), ours.toArray(new Class<?>[0]), pass);
    }

    private static void remotes(Class<?>[] of, Set<Class<?>> into) {
        for (Class<?> i : of) {
            if (i != witty.shim.rmi.Remote.class && witty.shim.rmi.Remote.class.isAssignableFrom(i)) into.add(i);
            remotes(i.getInterfaces(), into);
        }
    }

    /** The method of the same name and the same types by name. */
    private static Method find(Set<Class<?>> in, Method like) {
        Class<?>[] want = like.getParameterTypes();
        for (Class<?> i : in) {
            for (Method m : i.getMethods()) {
                Class<?>[] have = m.getParameterTypes();
                if (!m.getName().equals(like.getName()) || have.length != want.length) continue;
                boolean same = true;
                for (int k = 0; k < want.length; k++) same &= have[k].getName().equals(want[k].getName());
                if (same) return m;
            }
        }
        return null;
    }

    /** Runs the call as the sharing application's own, so what it makes there is its own and not the caller's. */
    private static Object call(final Object on, Apps.App from, final Method m, final Object[] args) throws Throwable {
        final Object[] out = new Object[1];
        final Throwable[] failed = new Throwable[1];
        Runnable r = new Runnable() {
            public void run() {
                try {
                    m.setAccessible(true);
                    out[0] = m.invoke(on, args);
                } catch (InvocationTargetException e) {
                    failed[0] = e.getCause();
                } catch (Throwable e) {
                    failed[0] = new witty.shim.rmi.RemoteException(e.toString());
                }
            }
        };
        if (from == null || from.group == null) {
            r.run();
        } else {
            Thread t = new Thread(from.group, r, "ixc");
            t.setDaemon(true);
            t.start();
            t.join(WAIT_MS);
            if (t.isAlive()) throw new witty.shim.rmi.RemoteException("no answer from the other application");
        }
        if (failed[0] == null) return out[0];
        // Its own classes are not the caller's: only what every application knows goes back as it is.
        if (failed[0].getClass().getClassLoader() instanceof DiscLoader) throw new witty.shim.rmi.RemoteException(failed[0].toString());
        throw failed[0];
    }
}
