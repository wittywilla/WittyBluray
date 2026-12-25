// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class NotBoundException extends Exception {
    public NotBoundException() {}
    public NotBoundException(String s) { super(s); }
}
