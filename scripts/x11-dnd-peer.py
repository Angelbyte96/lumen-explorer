#!/usr/bin/env python3
"""A small GTK 3 app on the other end of Lumen's X11 drag and drop (XDND).

GTK carries its own XDND implementation, the one Nautilus and most Linux apps
use, so scripts/test-x11-dnd.sh drives a drag between it and Lumen under Xvfb.

    x11-dnd-peer.py target OUT X Y
        A 300x300 window at X,Y that takes files (text/uri-list). The first drop
        writes "<action> <uri>" lines to OUT, then the app quits.
    x11-dnd-peer.py source FILE X Y OUT
        A 300x300 window at X,Y that drags FILE out as a text/uri-list. When the
        drag ends, writes "<action>" (what the target did, or "none") to OUT and
        quits.

It prints "ready" once its window is mapped.
"""

import os
import sys
import urllib.parse

# This is a test of X11: never let GTK pick Wayland because a session has it.
os.environ["GDK_BACKEND"] = "x11"

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

URI_LIST = Gtk.TargetEntry.new("text/uri-list", Gtk.TargetFlags.OTHER_APP, 0)
ACTIONS = Gdk.DragAction.COPY | Gdk.DragAction.MOVE


def action_name(action):
    if action & Gdk.DragAction.MOVE:
        return "move"
    if action & Gdk.DragAction.COPY:
        return "copy"
    return "none"


def window(x, y, title):
    win = Gtk.Window(title=title)
    win.set_default_size(300, 300)
    win.move(x, y)
    win.connect("destroy", Gtk.main_quit)
    win.connect("map-event", lambda *_: print("ready", flush=True))
    return win


def target(out, x, y):
    win = window(x, y, "dnd-peer-target")
    area = Gtk.EventBox()
    area.drag_dest_set(Gtk.DestDefaults.ALL, [URI_LIST], ACTIONS)

    def received(_widget, context, _x, _y, data, _info, time):
        uris = data.get_uris() or []
        action = action_name(context.get_selected_action())
        with open(out, "w") as f:
            for uri in uris:
                f.write(f"{action} {uri}\n")
        Gtk.drag_finish(context, bool(uris), False, time)
        GLib.timeout_add(200, Gtk.main_quit)

    area.connect("drag-data-received", received)
    win.add(area)
    win.show_all()


def source(path, x, y, out):
    win = window(x, y, "dnd-peer-source")
    area = Gtk.EventBox()
    area.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [URI_LIST], ACTIONS)
    uri = "file://" + urllib.parse.quote(path)

    def get(_widget, _context, data, _info, _time):
        data.set_uris([uri])

    def ended(_widget, context):
        # drag-end comes before the target's finish is known on a failed drop;
        # drag-failed below says "none" for those.
        write(action_name(context.get_selected_action()))

    def failed(_widget, _context, _result):
        write("none")
        return False

    done = []

    def write(action):
        if done:
            return
        done.append(action)
        with open(out, "w") as f:
            f.write(action + "\n")
        GLib.timeout_add(200, Gtk.main_quit)

    area.connect("drag-data-get", get)
    area.connect("drag-failed", failed)
    area.connect("drag-end", ended)
    win.add(area)
    win.show_all()


def main(argv):
    if len(argv) == 5 and argv[1] == "target":
        target(argv[2], int(argv[3]), int(argv[4]))
    elif len(argv) == 6 and argv[1] == "source":
        source(argv[2], int(argv[3]), int(argv[4]), argv[5])
    else:
        sys.exit(__doc__)
    Gtk.main()


if __name__ == "__main__":
    main(sys.argv)
