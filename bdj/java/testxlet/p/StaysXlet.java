// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package p;

import java.awt.Component;
import java.awt.event.KeyAdapter;
import java.awt.event.KeyEvent;
import javax.tv.xlet.Xlet;
import javax.tv.xlet.XletContext;
import org.bluray.system.RegisterAccess;
import org.havi.ui.HScene;
import org.havi.ui.HSceneFactory;

/**
 * The application that is bound to no title: it shares an object, and takes keys on a plain component that asked for
 * the focus. GPR 202 counts how often it was started, 206 is the last key, 207 says it ended.
 */
public class StaysXlet implements Xlet, Shared {
    /** Another application's copy of this class doesn't see it. */
    static int mark;
    private XletContext ctx;
    private int notes;

    private static void report(int gpr, int v) { RegisterAccess.getInstance().setGPR(gpr, v); }

    public void initXlet(XletContext c) {
        ctx = c;
        mark = 1;
        report(202, RegisterAccess.getInstance().getGPR(202) + 1);
        try {
            org.dvb.io.ixc.IxcRegistry.bind(c, "shared", this);
        } catch (Exception e) {
            report(208, 1);
        }
    }

    public void startXlet() {
        HScene s = HSceneFactory.getInstance().getDefaultHScene();
        Component plain = new Component() {};
        plain.setBounds(0, 0, 10, 10);
        s.add(plain);
        plain.addKeyListener(new KeyAdapter() {
            public void keyPressed(KeyEvent e) { report(206, e.getKeyCode()); }
        });
        s.setVisible(true);
        plain.requestFocus();
    }

    public synchronized int note() { return ++notes; }
    public void pauseXlet() {}
    public void destroyXlet(boolean u) { report(207, 1); }
}
