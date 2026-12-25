// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class MarshalException extends RemoteException {
    public MarshalException(String s) { super(s); }
    public MarshalException(String s, Exception e) { super(s, e); }
}
