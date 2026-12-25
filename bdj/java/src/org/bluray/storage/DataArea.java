// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.bluray.storage;

import witty.bdj.Host;

/** A disc's storage: every area shares the one allowance the file classes enforce. */
public class DataArea implements DataAreaInfo {
    private static final long ALLOWANCE = 64L << 20;
    public String getRoot() { return Host.STORE; }
    public long getTotalSpace() { return ALLOWANCE; }
    public long getFreeSpace() { return Math.max(0, ALLOWANCE - Host.stored()); }
    public void addListener(Object l) {}
    public void removeListener(Object l) {}
}
