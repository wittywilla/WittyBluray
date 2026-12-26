// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.bdj;

import java.io.File;
import java.io.IOException;
import java.lang.foreign.*;
import java.lang.invoke.MethodHandle;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;

/** What is asked of the system itself, past Java's own library: whose computer this is, and a socket. */
final class Whose {
    private Whose() {}
    private static final boolean WINDOWS = File.separatorChar == '\\', MAC = System.getProperty("os.name").startsWith("Mac");
    private static final ValueLayout.OfInt INT = ValueLayout.JAVA_INT;
    private static final AddressLayout AT = ValueLayout.ADDRESS;
    private static final String NT = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\", WIN = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\";

    /** Its name, which has to be the one it has outside: a box may have a name of its own. */
    static Object name(String real) throws Throwable {
        String n;
        if (WINDOWS) {
            n = setting("SYSTEM\\CurrentControlSet\\Control\\ComputerName\\ComputerName", "ComputerName");
        } else {
            try (Arena a = Arena.ofConfined()) {
                MemorySegment s = a.allocate(256);
                int r = (int) call("gethostname", FunctionDescriptor.of(INT, AT, ValueLayout.JAVA_LONG)).invoke(s, 255L);
                if (r != 0) throw new IOException("gethostname: " + r);
                n = s.getString(0);
            }
        }
        return n.equalsIgnoreCase(real);
    }

    /** The number it got when its system was installed, or that it was made with. */
    static Object number() throws Throwable {
        if (WINDOWS) return !setting("SOFTWARE\\Microsoft\\Cryptography", "MachineGuid").isEmpty();
        if (!MAC) return !Files.readString(Path.of("/etc/machine-id")).isBlank();
        try (Arena a = Arena.ofConfined()) {
            MemorySegment s = a.allocate(64), n = a.allocate(ValueLayout.JAVA_LONG);
            n.set(ValueLayout.JAVA_LONG, 0, 64);
            int r = (int) call("sysctlbyname", FunctionDescriptor.of(INT, AT, AT, AT, AT, ValueLayout.JAVA_LONG))
                .invoke(a.allocateFrom("kern.uuid"), s, n, MemorySegment.NULL, 0L);
            if (r != 0) throw new IOException("sysctlbyname: " + r);
            return !s.getString(0).isEmpty();
        }
    }

    static Object lastUser() throws Throwable {
        if (WINDOWS) return !setting(WIN + "Authentication\\LogonUI", "LastLoggedOnUser").isEmpty();
        if (MAC) return Files.readAllBytes(Path.of("/Library/Preferences/com.apple.loginwindow.plist")).length > 0;
        return any("/var/log/wtmp", "/var/log/lastlog", "/var/lib/wtmpdb/wtmp.db", "/var/lib/lastlog/lastlog2.db", "/run/user");
    }

    static Object accounts() throws Throwable {
        if (WINDOWS) return below(NT + "ProfileList", "ProfileImagePath");
        if (MAC) return any("/Users");
        return Files.readAllLines(Path.of("/etc/passwd")).stream().anyMatch(l -> l.split(":").length > 2 && l.split(":")[2].matches("[1-5]\\d{3}"));
    }

    static Object installed() throws Throwable {
        if (WINDOWS) return below(WIN + "Uninstall", "DisplayName");
        return MAC ? any("/Applications") : any("/var/lib/rpm", "/usr/lib/sysimage/rpm", "/var/lib/dpkg", "/usr/share/applications");
    }

    /** Whether one of these is a file that can be read or a folder that can be listed; else why the last isn't. */
    private static Object any(String... places) throws IOException {
        IOException why = null;
        for (String p : places) {
            Path at = Path.of(p);
            try {
                if (Files.isDirectory(at)) {
                    try (var in = Files.newDirectoryStream(at)) {
                        if (in.iterator().hasNext()) return p;
                    }
                } else if (Files.readAllBytes(at).length > 0) {
                    return p;
                }
            } catch (IOException e) {
                why = e;
            }
        }
        if (why != null) throw why;
        return false;
    }

    /** Calls this computer's port. On Windows a socket is asked of the device under every one, and to be given it is enough. */
    static Object socket(int port) throws Throwable {
        ValueLayout.OfLong LONG = ValueLayout.JAVA_LONG;
        try (Arena a = Arena.ofConfined()) {
            if (WINDOWS) {
                byte[] device = "\\Device\\Afd\\Endpoint".getBytes(StandardCharsets.UTF_16LE);
                MemorySegment text = a.allocate(16, 8), object = a.allocate(48, 8), h = a.allocate(8, 8), status = a.allocate(16, 8), kind = a.allocate(64, 8);
                text.set(ValueLayout.JAVA_SHORT, 0, (short) device.length);
                text.set(ValueLayout.JAVA_SHORT, 2, (short) device.length);
                text.set(AT, 8, a.allocateFrom(ValueLayout.JAVA_BYTE, device));
                object.set(INT, 0, 48);
                object.set(AT, 16, text);
                object.set(INT, 24, 0x40);
                kind.set(ValueLayout.JAVA_BYTE, 5, (byte) 15);
                kind.set(ValueLayout.JAVA_SHORT, 6, (short) 30);
                kind.setString(8, "AfdOpenPacketXX");
                kind.set(INT, 32, 2); // IPv4, a stream, TCP
                kind.set(INT, 36, 1);
                kind.set(INT, 40, 6);
                int r = (int) call("ntdll.dll", "NtCreateFile", FunctionDescriptor.of(INT, AT, INT, AT, AT, AT, INT, INT, INT, INT, AT, INT))
                    .invoke(h, 0xC0140000, object, status, MemorySegment.NULL, 0, 3, 3, 0x20, kind, 56);
                if (r < 0) throw new IOException("the device: " + Integer.toHexString(r));
                return true;
            }
            int s = (int) call("socket", FunctionDescriptor.of(INT, INT, INT, INT)).invoke(2, 1, 0);
            if (s < 0) throw new IOException("socket: " + s);
            MemorySegment to = a.allocate(16, 8);
            if (MAC) { to.set(ValueLayout.JAVA_BYTE, 0, (byte) 16); to.set(ValueLayout.JAVA_BYTE, 1, (byte) 2); } else to.set(ValueLayout.JAVA_SHORT, 0, (short) 2);
            to.set(ValueLayout.JAVA_BYTE, 2, (byte) (port >> 8));
            to.set(ValueLayout.JAVA_BYTE, 3, (byte) port);
            to.set(ValueLayout.JAVA_BYTE, 4, (byte) 127);
            to.set(ValueLayout.JAVA_BYTE, 7, (byte) 1);
            int r = (int) call("connect", FunctionDescriptor.of(INT, INT, AT, INT)).invoke(s, to, 16);
            call("close", FunctionDescriptor.of(INT, INT)).invoke(s);
            if (r != 0) throw new IOException("connect: " + r);
            return true;
        }
    }

    private static MethodHandle call(String name, FunctionDescriptor takes) { return call("advapi32.dll", name, takes); }

    private static MethodHandle call(String library, String name, FunctionDescriptor takes) {
        Linker l = Linker.nativeLinker();
        SymbolLookup in = WINDOWS ? SymbolLookup.libraryLookup(library, Arena.global()) : l.defaultLookup();
        return l.downcallHandle(in.find(name).orElseThrow(), takes);
    }

    private static final long MACHINE = 0xFFFFFFFF80000002L; // HKEY_LOCAL_MACHINE

    private static String setting(String key, String value) throws Throwable {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment out = a.allocate(4096, 8), n = a.allocateFrom(INT, 4096);
            int r = (int) call("RegGetValueW", FunctionDescriptor.of(INT, AT, AT, AT, INT, AT, AT, AT))
                .invoke(MemorySegment.ofAddress(MACHINE), wide(a, key), wide(a, value), 0xFFFF, MemorySegment.NULL, out, n);
            if (r != 0) throw new IOException("RegGetValue: " + r);
            return out.getString(0, StandardCharsets.UTF_16LE);
        }
    }

    /** Whether a key below this one can be named, and says this value. */
    private static Object below(String key, String value) throws Throwable {
        try (Arena a = Arena.ofConfined()) {
            MemorySegment h = a.allocate(AT);
            int r = (int) call("RegOpenKeyExW", FunctionDescriptor.of(INT, AT, AT, INT, INT, AT))
                .invoke(MemorySegment.ofAddress(MACHINE), wide(a, key), 0, 0x20019, h);
            if (r != 0) throw new IOException("RegOpenKeyEx: " + r);
            MethodHandle next = call("RegEnumKeyW", FunctionDescriptor.of(INT, AT, INT, AT, INT));
            for (int i = 0; ; i++) {
                MemorySegment name = a.allocate(1024, 8);
                r = (int) next.invoke(h.get(AT, 0), i, name, 512);
                if (r != 0) throw new IOException("RegEnumKey: " + r);
                try {
                    if (!setting(key + "\\" + name.getString(0, StandardCharsets.UTF_16LE), value).isEmpty()) return true;
                } catch (IOException e) {
                    // This one has no such value; the next may.
                }
            }
        }
    }

    private static MemorySegment wide(Arena a, String s) { return a.allocateFrom(s, StandardCharsets.UTF_16LE); }
}
