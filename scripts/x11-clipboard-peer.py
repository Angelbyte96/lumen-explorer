#!/usr/bin/env python3
"""A small GTK 3 app on the other end of Lumen's X11 clipboard.

GTK carries its own selection code (INCR included), the one Nautilus and most
Linux apps use, so scripts/test-x11-clipboard.sh copies files between it and
Lumen under Xvfb.

    x11-clipboard-peer.py own copy|cut LOG FILE...
        Puts the FILEs on CLIPBOARD as Nautilus does (x-special/gnome-copied-files
        and text/uri-list) and stays. Writes "owned" to LOG once it has it, then
        "asked <target>" for each request and "cleared" when it loses it.
    x11-clipboard-peer.py own text LOG TEXT
        The same with TEXT and no files.
    x11-clipboard-peer.py own --slow-targets|--slow-list|--hung-list SECONDS ...
        The same from an app that is busy: for SECONDS after "owned" it answers
        nothing; or each list asked for takes SECONDS to hand over, while the
        rest is still answered (--slow-list) or nothing at all is (--hung-list).
    x11-clipboard-peer.py read OUT
        Reads CLIPBOARD: writes x-special/gnome-copied-files to OUT.gnome and
        text/uri-list to OUT.uris, byte for byte (empty when not offered).
    x11-clipboard-peer.py owner
        Prints "yes" when an app holds CLIPBOARD, else "no".
"""

import os
import sys
import time
import urllib.parse

# This is a test of X11: never let GTK pick Wayland because a session has it.
os.environ["GDK_BACKEND"] = "x11"

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

GNOME = "x-special/gnome-copied-files"
URIS = "text/uri-list"
TEXTS = ["UTF8_STRING", "STRING", "text/plain;charset=utf-8", "text/plain"]
CLIPBOARD = Gdk.SELECTION_CLIPBOARD


def note(log, text):
    with open(log, "a") as f:
        f.write(text + "\n")


def own(mode, log, args, slow_targets=0.0, slow_list=0.0, hung_list=0.0):
    if mode == "text":
        data = {target: args[0].encode() for target in TEXTS}
    else:
        uris = ["file://" + urllib.parse.quote(os.path.abspath(path)) for path in args]
        data = {
            GNOME: "\n".join([mode] + uris).encode(),
            URIS: "".join(uri + "\r\n" for uri in uris).encode(),
        }
    holder = Gtk.Invisible()
    for target in data:
        Gtk.selection_add_target(holder, CLIPBOARD, Gdk.Atom.intern(target, False), 0)

    def get(_widget, selection, _info, _time):
        target = selection.get_target()
        note(log, f"asked {target.name()}")
        time.sleep(hung_list)
        if slow_list:
            # Busy with this list only: other requests are still answered.
            busy = GLib.MainLoop()
            GLib.timeout_add(int(slow_list * 1000), busy.quit)
            busy.run()
        selection.set(target, 8, data[target.name()])

    def lost(*_):
        note(log, "cleared")
        Gtk.main_quit()
        return True

    holder.connect("selection-get", get)
    holder.connect("selection-clear-event", lost)
    if not Gtk.selection_owner_set(holder, CLIPBOARD, Gdk.CURRENT_TIME):
        sys.exit("x11-clipboard-peer: CLIPBOARD could not be taken")
    Gdk.Display.get_default().sync()
    note(log, "owned")
    time.sleep(slow_targets)
    Gtk.main()


def read(out):
    clipboard = Gtk.Clipboard.get(CLIPBOARD)
    for target, suffix in ((GNOME, ".gnome"), (URIS, ".uris")):
        contents = clipboard.wait_for_contents(Gdk.Atom.intern(target, False))
        with open(out + suffix, "wb") as f:
            f.write(contents.get_data() if contents else b"")


def owner():
    # wait_for_targets asks the owner: with none, or one that lost it, no answer.
    found, _targets = Gtk.Clipboard.get(CLIPBOARD).wait_for_targets()
    print("yes" if found else "no")


def main(argv):
    slow = {}
    if len(argv) >= 4 and argv[1] == "own" and argv[2] in ("--slow-targets", "--slow-list", "--hung-list"):
        slow[argv[2][2:].replace("-", "_")] = float(argv[3])
        del argv[2:4]
    if len(argv) >= 5 and argv[1] == "own" and argv[2] in ("copy", "cut", "text"):
        own(argv[2], argv[3], argv[4:], **slow)
    elif len(argv) == 3 and argv[1] == "read":
        read(argv[2])
    elif argv[1:] == ["owner"]:
        owner()
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    # A wedged owner must not hang the suite.
    if sys.argv[1:2] != ["own"]:
        GLib.timeout_add_seconds(10, lambda: os._exit(1))
    main(sys.argv)
