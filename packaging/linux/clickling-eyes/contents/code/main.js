// SPDX-License-Identifier: GPL-3.0-or-later
// KWin 6. No repeating timers. While nobody is listening, motion only
// checks for a new listener once a second. Send only to its unique bus ID.
const timer = new QTimer();
timer.singleShot = true;
let receiver = "";
let nextCheck = 0;

function sendPosition() {
    if (!receiver)
        return;
    const p = workspace.cursorPos;
    callDBus(receiver, "/Eyes", "org.clickling.Eyes", "Move",
             String(p.x), String(p.y), String(workspace.virtualScreenSize.width));
}

function moved() {
    if (timer.active)
        return;
    const now = Date.now();
    if (now >= nextCheck) {
        nextCheck = now + 1000;
        callDBus("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                 "NameHasOwner", "org.clickling.Eyes", function(active) {
            if (!active) {
                receiver = "";
                return;
            }
            callDBus("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                     "GetNameOwner", "org.clickling.Eyes", function(owner) {
                if (owner && receiver !== owner) {
                    receiver = owner;
                    timer.start(16);
                }
            });
        });
    }
    if (receiver)
        timer.start(16);
}

timer.timeout.connect(sendPosition);
workspace.cursorPosChanged.connect(moved);
moved();
