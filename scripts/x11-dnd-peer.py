#!/usr/bin/env python3
"""A small GTK 3 app on the other end of Lumen's X11 drag and drop (XDND).

GTK carries its own XDND implementation, the one Nautilus and most Linux apps
use, so scripts/test-x11-dnd.sh drives a drag between it and Lumen under Xvfb.

    x11-dnd-peer.py target OUT X Y
        A 300x300 window at X,Y that takes files (text/uri-list). Writes "over"
        to OUT when a drag moves over it (so a case that expects nothing can
        tell the drag arrived), then "<action> <uri>" for each file of the drop
        and quits.
    x11-dnd-peer.py source FILE X Y OUT [copy-only]
        A 300x300 window at X,Y that drags FILE out as a text/uri-list. Writes
        "began" to OUT when the drag begins, then "<action>" (what the target
        did, or "none") when it ends and quits. With copy-only the drag offers a
        copy and nothing else (its XdndActionList is COPY alone), as a browser's
        download or a read-only place does: a target must not move the file, nor
        answer a move.
    x11-dnd-peer.py close
        Asks every top-level window that names an XdndProxy (Lumen's) to close,
        as a window manager's close button does (WM_DELETE_WINDOW), so Lumen
        takes its own way out. Prints how many it asked.
    x11-dnd-peer.py wait-lumen PID SECONDS
        Waits up to SECONDS for Lumen's window (process PID) to name an XdndProxy, which its
        drag and drop thread sets once it is up. Exits 0 when it does, 1 on timeout, 2 if PID
        died first.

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


def note(out, text):
    """Appends one line to OUT: the report of what the drag did here."""
    with open(out, "a") as f:
        f.write(text + "\n")


def target(out, x, y):
    win = window(x, y, "dnd-peer-target")
    area = Gtk.EventBox()
    area.drag_dest_set(Gtk.DestDefaults.ALL, [URI_LIST], ACTIONS)
    moved = []

    def motion(_widget, _context, _x, _y, _time):
        # The drag arrived: a case that expects no drop still knows it did.
        if not moved:
            moved.append(True)
            note(out, "over")
        return True

    def received(_widget, context, _x, _y, data, _info, time):
        uris = data.get_uris() or []
        action = action_name(context.get_selected_action())
        for uri in uris:
            note(out, f"{action} {uri}")
        Gtk.drag_finish(context, bool(uris), False, time)
        GLib.timeout_add(200, Gtk.main_quit)

    area.connect("drag-motion", motion)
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

    def began(_widget, _context):
        # The drag really started: no case passes just because the peer died.
        note(out, "began")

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
        note(out, action)
        GLib.timeout_add(200, Gtk.main_quit)

    area.connect("drag-data-get", get)
    area.connect("drag-begin", began)
    area.connect("drag-failed", failed)
    area.connect("drag-end", ended)
    win.add(area)
    win.show_all()


class Xlib:
    """The few Xlib calls the helpers below need, through ctypes (no X11 binding to install)."""

    def __init__(self):
        import ctypes

        self.ctypes = ctypes
        self.x = ctypes.CDLL("libX11.so.6")
        self.ulong, self.ptr = ctypes.c_ulong, ctypes.c_void_p
        self.x.XOpenDisplay.restype = self.ptr
        self.x.XInternAtom.restype = self.ulong
        self.x.XDefaultRootWindow.restype = self.ulong
        self.display = self.ptr(self.x.XOpenDisplay(None))
        if not self.display:
            sys.exit("no display")

    def atom(self, name):
        return self.ulong(self.x.XInternAtom(self.display, name, 0))

    def has(self, window, name):
        c = self.ctypes
        kind, form, count, after = self.ulong(), c.c_int(), self.ulong(), self.ulong()
        data = c.POINTER(c.c_ubyte)()
        self.x.XGetWindowProperty(self.display, self.ulong(window), self.atom(name), 0, 1, 0, self.ulong(0),
                                  c.byref(kind), c.byref(form), c.byref(count), c.byref(after), c.byref(data))
        return count.value > 0

    def lumen_windows(self):
        """Top-level windows that name an XdndProxy and take WM_DELETE_WINDOW: Lumen's, once its
        X11 drag and drop thread is up (it sets XdndProxy only then)."""
        c = self.ctypes
        root, parent, children, count = self.ulong(), self.ulong(), c.POINTER(self.ulong)(), c.c_uint()
        self.x.XQueryTree(self.display, self.ulong(self.x.XDefaultRootWindow(self.display)), c.byref(root),
                          c.byref(parent), c.byref(children), c.byref(count))
        return [w for w in (children[i] for i in range(count.value))
                if self.has(w, b"XdndProxy") and self.has(w, b"WM_PROTOCOLS")]


def wait_lumen(pid, timeout):
    """Polls until Lumen's window names its XdndProxy: the drag and drop thread is running and
    announces the window as a drop target. Exits 0 then, 1 on timeout, 2 if PID (Lumen) died."""
    import time

    xlib = Xlib()
    deadline = time.monotonic() + timeout
    while True:
        if xlib.lumen_windows():
            return
        try:
            os.kill(pid, 0)
        except OSError:
            sys.exit(2)
        if time.monotonic() >= deadline:
            sys.exit(1)
        time.sleep(0.1)


def close():
    xlib = Xlib()
    ctypes, ulong, ptr = xlib.ctypes, xlib.ulong, xlib.ptr

    class ClientMessage(ctypes.Structure):
        _fields_ = [("type", ctypes.c_int), ("serial", ulong), ("send_event", ctypes.c_int), ("display", ptr),
                    ("window", ulong), ("message_type", ulong), ("format", ctypes.c_int),
                    ("data", ctypes.c_long * 5), ("pad", ctypes.c_long * 12)]

    asked = 0
    for window in xlib.lumen_windows():
        message = ClientMessage(type=33, window=window, message_type=xlib.atom(b"WM_PROTOCOLS").value, format=32)
        message.data[0] = xlib.atom(b"WM_DELETE_WINDOW").value
        xlib.x.XSendEvent(xlib.display, ulong(window), 0, ulong(0), ctypes.byref(message))
        asked += 1
    xlib.x.XFlush(xlib.display)
    print(asked)


def main(argv):
    if argv[1:] == ["close"]:
        return close()
    if len(argv) == 4 and argv[1] == "wait-lumen":
        return wait_lumen(int(argv[2]), float(argv[3]))
    if len(argv) == 5 and argv[1] == "target":
        target(argv[2], int(argv[3]), int(argv[4]))
    elif len(argv) in (6, 7) and argv[1] == "source":
        source(argv[2], int(argv[3]), int(argv[4]), argv[5], len(argv) == 7 and argv[6] == "copy-only")
    else:
        sys.exit(__doc__)
    Gtk.main()


if __name__ == "__main__":
    main(sys.argv)
