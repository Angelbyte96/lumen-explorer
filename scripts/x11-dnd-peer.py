#!/usr/bin/env python3
"""A small GTK 3 app on the other end of Lumen's X11 drag and drop (XDND).

GTK carries its own XDND implementation, the one Nautilus and most Linux apps
use, so scripts/test-x11-dnd.sh drives a drag between it and Lumen under Xvfb.

    x11-dnd-peer.py target OUT X Y [text-only|refuse]
        A 300x300 window at X,Y that takes files (text/uri-list). Writes "over"
        to OUT when a drag moves over it (so a case that expects nothing can
        tell the drag arrived), then "<action> <uri>" for each file of the drop
        and quits. With text-only it takes plain text and nothing else, as a
        terminal or an editor does, and writes "<action> text <the text>". With
        refuse it takes no drop: every position is answered with no action and
        a drop is declined (it writes "over", and "drop" if one reaches it).
    x11-dnd-peer.py source FILE X Y OUT [copy-only|move-only]
        A 300x300 window at X,Y that drags FILE out as a text/uri-list. Writes
        "began" to OUT when the drag begins, "delete" if the target finished
        with a move (GTK then asks the source to delete its files), then
        "<action>" (what the target did, or "none") when it ends and quits.
        With copy-only the drag offers a copy and nothing else (its
        XdndActionList is COPY alone), as a browser's download or a read-only
        place does: a target must not move the file, nor answer a move. With
        move-only it offers a move and nothing else: it must never be told a
        move finished, or it would delete files Lumen is still moving.
    x11-dnd-peer.py close
        Asks every top-level window that names an XdndProxy (Lumen's) to close,
        as a window manager's close button does (WM_DELETE_WINDOW), so Lumen
        takes its own way out. Prints how many it asked.
    x11-dnd-peer.py wait-lumen PID SECONDS
        Waits up to SECONDS for Lumen's window (the top-level window whose _NET_WM_PID is PID,
        not another Lumen's) to name an XdndProxy, which its drag and drop thread sets once it
        is up. Exits 0 when it does, 1 on timeout, 2 if PID died first, 3 if the wait could not
        run (no display, no libX11, bad arguments, an unexpected error; it says why on stderr).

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


def target(out, x, y, mode=""):
    win = window(x, y, "dnd-peer-target")
    area = Gtk.EventBox()
    moved = []
    if mode == "refuse":
        return refuse(win, area, out, moved)
    if mode == "text-only":
        # Plain text and no file list: what a terminal or an editor offers.
        area.drag_dest_set(Gtk.DestDefaults.ALL, [], ACTIONS)
        area.drag_dest_add_text_targets()
    else:
        area.drag_dest_set(Gtk.DestDefaults.ALL, [URI_LIST], ACTIONS)

    def motion(_widget, _context, _x, _y, _time):
        # The drag arrived: a case that expects no drop still knows it did.
        if not moved:
            moved.append(True)
            note(out, "over")
        return True

    def received(_widget, context, _x, _y, data, _info, time):
        action = action_name(context.get_selected_action())
        if mode == "text-only":
            text = data.get_text() or ""
            note(out, f"{action} text {text}")
            Gtk.drag_finish(context, bool(text), False, time)
            GLib.timeout_add(200, Gtk.main_quit)
            return
        uris = data.get_uris() or []
        for uri in uris:
            note(out, f"{action} {uri}")
        Gtk.drag_finish(context, bool(uris), False, time)
        GLib.timeout_add(200, Gtk.main_quit)

    area.connect("drag-motion", motion)
    area.connect("drag-data-received", received)
    win.add(area)
    win.show_all()


def refuse(win, area, out, moved):
    """A target that takes no drop: every position is answered with no action
    and a drop is declined."""
    area.drag_dest_set(0, [URI_LIST], ACTIONS)

    def motion(_widget, context, _x, _y, time):
        if not moved:
            moved.append(True)
            note(out, "over")
        Gdk.drag_status(context, 0, time)
        return True

    def dropped(_widget, _context, _x, _y, _time):
        note(out, "drop")
        return False

    area.connect("drag-motion", motion)
    area.connect("drag-drop", dropped)
    win.add(area)
    win.show_all()


def source(path, x, y, out, mode):
    win = window(x, y, "dnd-peer-source")
    area = Gtk.EventBox()
    actions = {"copy-only": Gdk.DragAction.COPY, "move-only": Gdk.DragAction.MOVE}.get(mode, ACTIONS)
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

    def deleted(_widget, _context):
        # The target finished with a move: the source is told to delete its files.
        note(out, "delete")

    area.connect("drag-data-get", get)
    area.connect("drag-data-delete", deleted)
    area.connect("drag-begin", began)
    area.connect("drag-failed", failed)
    area.connect("drag-end", ended)
    win.add(area)
    win.show_all()


# Exit codes of wait-lumen: 0 ready, 1 timeout, 2 Lumen died, 3 the wait itself could not run
# (no display, no libX11, bad arguments, an unexpected error).
EXIT_TIMEOUT, EXIT_DIED, EXIT_SETUP = 1, 2, 3


def setup_failed(message):
    print(f"x11-dnd-peer: {message}", file=sys.stderr)
    sys.exit(EXIT_SETUP)


class Xlib:
    """The few Xlib calls the helpers below need, through ctypes (no X11 binding to install)."""

    def __init__(self):
        import ctypes

        self.ctypes = ctypes
        try:
            self.x = ctypes.CDLL("libX11.so.6")
        except OSError as error:
            setup_failed(f"cannot load libX11: {error}")
        self.ulong, self.ptr = ctypes.c_ulong, ctypes.c_void_p
        self.x.XOpenDisplay.restype = self.ptr
        self.x.XInternAtom.restype = self.ulong
        self.x.XDefaultRootWindow.restype = self.ulong
        # A window can vanish between listing the top-level windows and reading one of them
        # (BadWindow); Xlib's default handler would end this process. Errors are ignored: the
        # call that failed reports nothing, and that window is skipped. Kept on self so the
        # callback is not freed while Xlib may call it.
        self.on_error = ctypes.CFUNCTYPE(ctypes.c_int, self.ptr, self.ptr)(lambda _display, _event: 0)
        self.x.XSetErrorHandler(self.on_error)
        self.display = self.ptr(self.x.XOpenDisplay(None))
        if not self.display:
            setup_failed("cannot open the X display (is DISPLAY set?)")

    def atom(self, name):
        return self.ulong(self.x.XInternAtom(self.display, name, 0))

    def first_value(self, window, name):
        """The first 32-bit value of the property NAME on WINDOW, or None (no property, or the
        window is gone)."""
        c = self.ctypes
        kind, form, count, after = self.ulong(), c.c_int(), self.ulong(), self.ulong()
        data = c.POINTER(self.ulong)()
        status = self.x.XGetWindowProperty(self.display, self.ulong(window), self.atom(name), c.c_long(0),
                                           c.c_long(1), 0, self.ulong(0), c.byref(kind), c.byref(form), c.byref(count),
                                           c.byref(after), c.byref(data))
        if status != 0 or count.value == 0 or not data:
            return None
        # Only 32-bit properties are read as numbers; any other format just exists.
        value = data[0] if form.value == 32 else -1
        self.x.XFree(data)
        return value

    def has(self, window, name):
        return self.first_value(window, name) is not None

    def lumen_windows(self, pid=None):
        """Top-level windows that name an XdndProxy and take WM_DELETE_WINDOW: Lumen's, once its
        X11 drag and drop thread is up (it sets XdndProxy only then). With PID, only the one
        whose _NET_WM_PID (winit sets it) is PID: not a previous Lumen's, still on screen."""
        c = self.ctypes
        root, parent, children, count = self.ulong(), self.ulong(), c.POINTER(self.ulong)(), c.c_uint()
        status = self.x.XQueryTree(self.display, self.ulong(self.x.XDefaultRootWindow(self.display)),
                                   c.byref(root), c.byref(parent), c.byref(children), c.byref(count))
        if not status or not children:
            return []
        windows = [children[i] for i in range(count.value)]
        self.x.XFree(children)
        return [w for w in windows
                if self.has(w, b"XdndProxy") and self.has(w, b"WM_PROTOCOLS")
                and (pid is None or self.first_value(w, b"_NET_WM_PID") == pid)]


def wait_lumen(pid, timeout):
    """Polls until the window of Lumen's process PID names its XdndProxy: the drag and drop
    thread is running and announces the window as a drop target. Exits 0 then, 1 on timeout,
    2 if PID died first, 3 if the wait could not run."""
    import time

    xlib = Xlib()
    deadline = time.monotonic() + timeout
    while True:
        if xlib.lumen_windows(pid):
            return
        try:
            os.kill(pid, 0)
        except OSError:
            sys.exit(EXIT_DIED)
        if time.monotonic() >= deadline:
            sys.exit(EXIT_TIMEOUT)
        time.sleep(0.1)


def wait_lumen_command(args):
    """wait-lumen PID SECONDS, with every failure that is not a timeout or a dead Lumen
    reported as EXIT_SETUP."""
    try:
        if len(args) != 2:
            setup_failed("usage: x11-dnd-peer.py wait-lumen PID SECONDS")
        try:
            pid, timeout = int(args[0]), float(args[1])
        except ValueError:
            setup_failed("wait-lumen needs a numeric PID and SECONDS")
        wait_lumen(pid, timeout)
    except SystemExit:
        raise
    except Exception as error:  # noqa: BLE001 - anything unexpected is a failure of the wait, not a timeout
        setup_failed(f"wait-lumen failed: {type(error).__name__}: {error}")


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
    if argv[1:2] == ["wait-lumen"]:
        return wait_lumen_command(argv[2:])
    if len(argv) in (5, 6) and argv[1] == "target":
        target(argv[2], int(argv[3]), int(argv[4]), argv[5] if len(argv) == 6 else "")
    elif len(argv) in (6, 7) and argv[1] == "source":
        source(argv[2], int(argv[3]), int(argv[4]), argv[5], argv[6] if len(argv) == 7 else "")
    else:
        sys.exit(__doc__)
    Gtk.main()


if __name__ == "__main__":
    main(sys.argv)
