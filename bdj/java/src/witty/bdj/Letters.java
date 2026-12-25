// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.awt.Font;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;

/**
 * The runtime's own font for the names every Java has ("SansSerif", "Serif", ...). In a room on macOS no font of the
 * computer's can be read, and Java would draw empty boxes for them there: it looks for the system's fonts alone. On
 * Linux the runtime's settings file does this.
 */
final class Letters {
    private Letters() {}

    static final String OWN = "IBM Plex Sans";
    private static final String[] NAMES = {"Dialog", "DialogInput", "SansSerif", "Serif", "Monospaced", "Lucida Grande"};

    /** Before anything is drawn. Java's font parts have to be open to this program (--add-exports java.desktop/sun.font). */
    static void install() {
        if (!java.lang.System.getProperty("os.name", "").startsWith("Mac")) return;
        try {
            Class<?> font2d = Class.forName("sun.font.Font2D"), family = Class.forName("sun.font.FontFamily");
            Method of = Class.forName("sun.font.FontUtilities").getMethod("getFont2D", Font.class);
            Method set = family.getMethod("setFont", font2d, int.class);
            Constructor<?> make = family.getConstructor(String.class, boolean.class, int.class);
            Object[] faces = new Object[4];
            for (int style = 0; style < 4; style++) {
                Font f = new Font(OWN, style, 12);
                if (!f.getFamily().equals(OWN)) throw new IllegalStateException("the runtime's font is missing");
                faces[style] = of.invoke(null, f);
            }
            for (String name : NAMES) {
                Object all = make.newInstance(name, true, Integer.MAX_VALUE);
                for (int style = 0; style < 4; style++) set.invoke(all, faces[style], style);
            }
        } catch (ReflectiveOperationException | RuntimeException e) {
            Host.log("no letters: " + e);
        }
    }
}
