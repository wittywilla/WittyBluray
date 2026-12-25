// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.davic.media;
/** The position was moved. */
public class MediaTimePositionChangedEvent extends javax.media.MediaTimeSetEvent {
    public MediaTimePositionChangedEvent(javax.media.Controller source, javax.media.Time time) { super(source, time); }
}
