// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package p;

/** What one application of the two-application test disc shares with the other. */
public interface Shared extends java.rmi.Remote {
    /** Counts the call and says how many there have been. */
    int note() throws java.rmi.RemoteException;
}
