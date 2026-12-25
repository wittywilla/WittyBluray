// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package witty.shim.rmi;

public class AlreadyBoundException extends Exception {
    public AlreadyBoundException() {}
    public AlreadyBoundException(String s) { super(s); }
}
