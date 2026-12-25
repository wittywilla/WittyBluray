// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.bluray.storage;
/** How much room a disc's storage has. */
public interface DataAreaInfo {
    long getTotalSpace();
    long getFreeSpace();
}
