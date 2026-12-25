// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class UnexpectedException extends RemoteException {
    public UnexpectedException(String s) { super(s); }
    public UnexpectedException(String s, Exception e) { super(s, e); }
}
