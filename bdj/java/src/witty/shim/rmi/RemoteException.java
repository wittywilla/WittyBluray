// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class RemoteException extends java.io.IOException {
    public Throwable detail;
    public RemoteException() {}
    public RemoteException(String s) { super(s); }
    public RemoteException(String s, Throwable cause) {
        super(s);
        detail = cause;
    }
    public String getMessage() { return detail == null ? super.getMessage() : super.getMessage() + "; nested exception is: \n\t" + detail; }
    public Throwable getCause() { return detail; }
}
