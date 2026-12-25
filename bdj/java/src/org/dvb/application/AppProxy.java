// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
package org.dvb.application;
public interface AppProxy {
    int STARTED = 0, DESTROYED = 1, NOT_LOADED = 2, PAUSED = 3;
    int getState();
    void start();
    void start(String[] args);
    void stop(boolean forced);
    void pause();
    void resume();
    void addAppStateChangeEventListener(AppStateChangeEventListener l);
    void removeAppStateChangeEventListener(AppStateChangeEventListener l);
}
