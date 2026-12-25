// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class NoSuchObjectException extends RemoteException {
    public NoSuchObjectException(String s) { super(s); }
}
