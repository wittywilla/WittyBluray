// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class AccessException extends RemoteException {
    public AccessException(String s) { super(s); }
    public AccessException(String s, Exception e) { super(s, e); }
}
