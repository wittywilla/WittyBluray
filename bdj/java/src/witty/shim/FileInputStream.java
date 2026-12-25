// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim;

public class FileInputStream extends java.io.FileInputStream {
    public FileInputStream(String path) throws java.io.FileNotFoundException { super(check(path)); }
    public FileInputStream(File f) throws java.io.FileNotFoundException { super(check(f.getPath())); }
    private static java.io.File check(String p) throws java.io.FileNotFoundException { return Roots.open(p, false); }
}
