// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class UnmarshalException extends RemoteException {
    public UnmarshalException(String s) { super(s); }
    public UnmarshalException(String s, Exception e) { super(s, e); }
}
