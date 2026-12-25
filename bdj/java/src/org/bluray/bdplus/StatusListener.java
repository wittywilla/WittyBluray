// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.bluray.bdplus;
/** What a menu links beside {@link Status}. BD+ is not present on this player, so nothing ever calls it. */
public interface StatusListener {
    void receive(int event);
}
