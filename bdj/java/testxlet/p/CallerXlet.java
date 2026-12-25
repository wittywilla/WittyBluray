// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package p;

import javax.tv.xlet.Xlet;
import javax.tv.xlet.XletContext;
import org.bluray.system.RegisterAccess;
import org.dvb.application.AppID;
import org.dvb.application.AppProxy;
import org.dvb.application.AppsDatabase;

/**
 * The application that ends with its title: each time it starts it calls what the other one shares. GPR 200 is how
 * often that has been called, 203 that the other one counts as started, 205 that its classes are not this one's.
 */
public class CallerXlet implements Xlet {
    private XletContext ctx;

    private static void report(int gpr, int v) { RegisterAccess.getInstance().setGPR(gpr, v); }

    public void initXlet(XletContext c) { ctx = c; }

    public void startXlet() {
        new Thread() {
            public void run() {
                for (int i = 0; i < 500; i++) {
                    try {
                        Shared other = (Shared) org.dvb.io.ixc.IxcRegistry.lookup(ctx, "/12345678/4001/shared");
                        AppProxy proxy = AppsDatabase.getAppsDatabase().getAppProxy(new AppID(0x12345678, 0x4001));
                        if (proxy.getState() != AppProxy.STARTED) throw new IllegalStateException();
                        report(203, AppProxy.STARTED == 0 ? 1 : 2);
                        report(205, StaysXlet.mark == 0 ? 1 : 2);
                        report(200, other.note());
                        return;
                    } catch (Exception e) {
                        try {
                            Thread.sleep(20);
                        } catch (InterruptedException x) {
                            return;
                        }
                    }
                }
                report(209, 1);
            }
        }.start();
    }

    public void pauseXlet() {}
    public void destroyXlet(boolean u) {}
}
