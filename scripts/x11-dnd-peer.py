#!/usr/bin/env python3
"""A small GTK 3 app on the other end of Lumen's X11 drag and drop (XDND).

GTK carries its own XDND implementation, the one Nautilus and most Linux apps
use, so scripts/test-x11-dnd.sh drives a drag between it and Lumen under Xvfb.

    x11-dnd-peer.py target OUT X Y
        A 300x300 window at X,Y that takes files (text/uri-list). The first drop
        writes "<action> <uri>" lines to OUT, then the app quits.
    x11-dnd-peer.py source FILE X Y OUT [copy-only]
        A 300x300 window at X,Y that drags FILE out as a text/uri-list. When the
        drag ends, writes "<action>" (what the target did, or "none") to OUT and
        quits. With copy-only the drag offers a copy and nothing else (its
        XdndActionList is COPY alone), as a browser's download or a read-only
        place does: a target must not move the file, nor answer a move.
    x11-dnd-peer.py close
        Asks every top-level window that names an XdndProxy (Lumen's) to close,
        as a window manager's close button does (WM_DELETE_WINDOW), so Lumen
        takes its own way out. Prints how many it asked.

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


def source(path, x, y, out, copy_only):
    win = window(x, y, "dnd-peer-source")
    area = Gtk.EventBox()
    actions = Gdk.DragAction.COPY if copy_only else ACTIONS
    area.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [URI_LIST], actions)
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


def close():
    import ctypes

    x = ctypes.CDLL("libX11.so.6")
    ulong, ptr = ctypes.c_ulong, ctypes.c_void_p
    x.XOpenDisplay.restype = ptr
    x.XInternAtom.restype = ulong
    x.XDefaultRootWindow.restype = ulong
    display = ptr(x.XOpenDisplay(None))
    if not display:
        sys.exit("no display")

    def atom(name):
        return ulong(x.XInternAtom(display, name, 0))

    def has(window, name):
        kind, form, count, after = ulong(), ctypes.c_int(), ulong(), ulong()
        data = ctypes.POINTER(ctypes.c_ubyte)()
        x.XGetWindowProperty(display, ulong(window), atom(name), 0, 1, 0, ulong(0), ctypes.byref(kind),
                             ctypes.byref(form), ctypes.byref(count), ctypes.byref(after), ctypes.byref(data))
        return count.value > 0

    class ClientMessage(ctypes.Structure):
        _fields_ = [("type", ctypes.c_int), ("serial", ulong), ("send_event", ctypes.c_int), ("display", ptr),
                    ("window", ulong), ("message_type", ulong), ("format", ctypes.c_int),
                    ("data", ctypes.c_long * 5), ("pad", ctypes.c_long * 12)]

    root, parent, children, count = ulong(), ulong(), ctypes.POINTER(ulong)(), ctypes.c_uint()
    x.XQueryTree(display, ulong(x.XDefaultRootWindow(display)), ctypes.byref(root), ctypes.byref(parent),
                 ctypes.byref(children), ctypes.byref(count))
    asked = 0
    for window in [children[i] for i in range(count.value)]:
        if has(window, b"XdndProxy") and has(window, b"WM_PROTOCOLS"):
            message = ClientMessage(type=33, window=window, message_type=atom(b"WM_PROTOCOLS").value, format=32)
            message.data[0] = atom(b"WM_DELETE_WINDOW").value
            x.XSendEvent(display, ulong(window), 0, ulong(0), ctypes.byref(message))
            asked += 1
    x.XFlush(display)
    print(asked)


def main(argv):
    if argv[1:] == ["close"]:
        return close()
    if len(argv) == 5 and argv[1] == "target":
        target(argv[2], int(argv[3]), int(argv[4]))
    elif len(argv) in (6, 7) and argv[1] == "source":
        source(argv[2], int(argv[3]), int(argv[4]), argv[5], len(argv) == 7 and argv[6] == "copy-only")
    else:
        sys.exit(__doc__)
    Gtk.main()


if __name__ == "__main__":
    main(sys.argv)
