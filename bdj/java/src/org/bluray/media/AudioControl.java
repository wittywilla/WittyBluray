// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.bluray.media;
/** Which of the playing sound tracks is heard. */
public interface AudioControl extends javax.media.Control {
    int getCurrentStreamNumber();
    void selectStreamNumber(int n) throws StreamNotAvailableException, org.davic.media.NotAuthorizedException;
    int[] listAvailableStreamNumbers();
}
