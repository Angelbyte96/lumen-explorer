#!/usr/bin/env bash
# Drag and drop between Lumen and another app on X11, end to end, with no
# screen: Lumen runs as an X11 client on its own Xvfb, a small GTK 3 app
# (scripts/x11-dnd-peer.py, GTK's own XDND, as Nautilus uses) is the other end,
# and xdotool moves the pointer and holds the button.
#
#   scripts/test-x11-dnd.sh [path/to/lumen]      (default: target/debug/lumen)
#
# Drops into Lumen (a file lands in the folder on screen, Ctrl copies, a
# copy-only source is copied from, a move-only source is moved from and asked
# to delete nothing, the toolbar and the Trash refuse), drags out of Lumen (a file lands
# on the peer and stays here, Escape gives the peer nothing, and the next drag
# in the same session still works; a drop over nothing, on a target that takes
# only text and on one that refuses leaves the file untouched, byte for byte)
# and a clean close.
#
# Needs Xvfb, xdotool, python3 with GTK 3 (python3-gi, gir1.2-gtk-3.0) and an
# OpenGL driver Xvfb can use (Mesa). Exits non-zero when a case fails.
set -euo pipefail

lumen=$(realpath "${1:-target/debug/lumen}")
peer=$(realpath "$(dirname "$0")/x11-dnd-peer.py")
work=$(mktemp -d)
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    wait 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

# Its own display, whichever number is free.
exec 3<> <(:)
Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
pids+=($!)
read -r -t 10 number <&3 || { echo "Xvfb did not start"; cat "$work/xvfb.log"; exit 1; }
export DISPLAY=":$number" GDK_BACKEND=x11
unset WAYLAND_DISPLAY
# Lumen's settings and trash stay in the scratch directory.
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share"
mkdir -p "$HOME"

failed=0
pass() { echo "ok   - $1"; }
fail() { echo "FAIL - $1"; failed=1; }

# Waits until $1 holds at least $2 lines, for up to 10 s.
wait_for_lines() {
    for _ in $(seq 100); do
        [[ -f $1 ]] && (( $(wc -l <"$1") >= $2 )) && return 0
        sleep 0.1
    done
    return 1
}

# Waits until the peer's log $1 says "ready" (its window is mapped and takes part in XDND),
# for up to 15 s: the first python3 + GTK start on a cold runner can take several seconds, and
# a drag pressed before the window exists never begins. $2 is the peer's pid: if it died, say so.
wait_peer_ready() {
    for _ in $(seq 150); do
        # A moment more for the server to settle the map before the pointer is used.
        grep -qx ready "$1" 2>/dev/null && { sleep 0.3; return 0; }
        kill -0 "$2" 2>/dev/null || { echo "FAIL - the drag and drop peer exited before it was ready"; cat "$1"; exit 1; }
        sleep 0.1
    done
    echo "FAIL - the drag and drop peer was not ready after 15 s"
    cat "$1"
    exit 1
}

# Waits at most 3 s for the peer $1 to quit, then kills it: a peer that never
# finishes (the drag it waits for never came) must not hang the suite.
stop_peer() {
    local peer=$1
    for _ in $(seq 30); do
        kill -0 "$peer" 2>/dev/null || break
        sleep 0.1
    done
    if kill -0 "$peer" 2>/dev/null; then kill "$peer" 2>/dev/null || true; fi
    wait "$peer" 2>/dev/null || true
}

# Starts Lumen on folder $1 (its window opens at 0,0: there is no window manager).
start_lumen() {
    "$lumen" "$1" >"$work/lumen.log" 2>&1 &
    lumen_pid=$!
    pids+=("$lumen_pid")
    # Ready is a window on screen that names its XdndProxy (its drag and drop thread is up).
    # A Lumen that could not open its window (no OpenGL, no display) fails
    # every case for the same reason: say why once and stop.
    local status=0
    python3 "$peer" wait-lumen "$lumen_pid" 20 || status=$?
    case $status in
        0) ;;
        1) echo "FAIL - Lumen's window did not announce itself as a drop target within 20 s"
           cat "$work/lumen.log"; exit 1 ;;
        2) echo "FAIL - Lumen exited at start"
           cat "$work/lumen.log"; exit 1 ;;
        *) echo "FAIL - could not wait for Lumen's window (peer helper exit status $status, see above)"
           cat "$work/lumen.log"; exit 1 ;;
    esac
    # And mapped: the drag out cases look it up as a visible window.
    for _ in $(seq 100); do
        [[ -n $(xdotool search --onlyvisible --pid "$lumen_pid" 2>/dev/null) ]] && return 0
        sleep 0.1
    done
    echo "FAIL - Lumen has no visible window 10 s after it started"
    cat "$work/lumen.log"
    exit 1
}

# Stops Lumen and waits (5 s at most, then kill -9) until the process is gone, so the next
# case never sees the old window: its X connection closes with it.
stop_lumen() {
    kill "$lumen_pid" 2>/dev/null || true
    for _ in $(seq 50); do
        kill -0 "$lumen_pid" 2>/dev/null || break
        sleep 0.1
    done
    if kill -0 "$lumen_pid" 2>/dev/null; then kill -9 "$lumen_pid" 2>/dev/null || true; fi
    wait "$lumen_pid" 2>/dev/null || true
}

# drag_in NAME DROP_X DROP_Y KEY [copy-only]: the peer drags a fresh file
# NAME from its folder onto Lumen at DROP_X,DROP_Y, KEY (or "none") held.
# Leaves what the peer reported in $said and whether a drag began in $began.
drag_in() {
    local name=$1 x=$2 y=$3 key=$4 mode=${5:-}
    local out="$work/said-$name"
    local peer_pid
    echo "$name" >"$work/from/$name"
    python3 "$peer" source "$work/from/$name" 800 100 "$out" $mode >"$work/peer.log" 2>&1 &
    peer_pid=$!
    pids+=("$peer_pid")
    wait_peer_ready "$work/peer.log" "$peer_pid"
    xdotool mousemove 900 200 mousedown 1
    [[ $key != none ]] && xdotool keydown "$key"
    for step in 860 800 740 680 620 560 500; do
        xdotool mousemove "$step" 250
        sleep 0.1
    done
    for _ in 1 2 3 4 5 6; do
        xdotool mousemove "$x" "$y"
        sleep 0.1
        xdotool mousemove "$((x + 1))" "$y"
        sleep 0.1
    done
    xdotool mouseup 1
    [[ $key != none ]] && xdotool keyup "$key"
    # Two lines: "began" and what the target did.
    wait_for_lines "$out" 2 || true
    stop_peer "$peer_pid"
    said=$(tail -n1 "$out" 2>/dev/null || echo none)
    began=$(head -n1 "$out" 2>/dev/null || true)
}

# drag_out NAME drop|escape [text-only|refuse]: the peer's target waits right of
# Lumen's window (which must be shrunk first); the file NAME is dragged from
# Lumen's list and let go over it, or Escape cancels before the release. The
# target takes files, or only text, or refuses everything. Leaves the target's
# report in $lines.
drag_out() {
    local name=$1 how=$2 kind=${3:-}
    local out="$work/out-$name-$how-$kind"
    local peer_pid
    rm -f "$out"
    python3 "$peer" target "$out" 700 100 $kind >"$work/peer-target.log" 2>&1 &
    peer_pid=$!
    pids+=("$peer_pid")
    wait_peer_ready "$work/peer-target.log" "$peer_pid"
    # There is no window manager: the keyboard focus is not handed to Lumen on a
    # pointer drag, so it is given here (as a window manager keeps it there).
    xdotool windowfocus "$lumen_id"
    sleep 0.2
    # The only row of the folder is selected: a press anywhere on it drags it.
    xdotool mousemove 300 105 mousedown 1
    for step in 340 380 420 460 500 550 590; do
        xdotool mousemove "$step" 150
        sleep 0.1
    done
    for step in 620 660 700 760 820 870; do
        xdotool mousemove "$step" 200
        sleep 0.1
    done
    sleep 0.3
    if [[ $how == escape ]]; then
        xdotool key Escape
        sleep 0.3
    fi
    xdotool mouseup 1
    # The target reports the motion, then either the drop or nothing.
    sleep 2
    stop_peer "$peer_pid"
    lines=$(cat "$out" 2>/dev/null || true)
}

# drag_out_to_nothing NAME: the file NAME is dragged out of Lumen's window to
# an empty part of the screen, where no window takes a drop, and let go there.
drag_out_to_nothing() {
    xdotool windowfocus "$lumen_id"
    sleep 0.2
    xdotool mousemove 300 105 mousedown 1
    for step in 340 380 420 460 500 550 590; do
        xdotool mousemove "$step" 150
        sleep 0.1
    done
    for step in 700 800 900 1000 1100; do
        xdotool mousemove "$step" 400
        sleep 0.1
    done
    sleep 0.3
    xdotool mouseup 1
    sleep 1
}

mkdir -p "$work/from" "$work/here/sub"
start_lumen "$work/here"

drag_in plain.txt 400 300 none
[[ $began == began && $said == move && -f $work/here/plain.txt && ! -e $work/from/plain.txt ]] \
    && pass "a plain drop on the list moves the file into the folder on screen" \
    || fail "plain drop: began '$began', peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in ctrl.txt 400 300 ctrl
[[ $began == began && $said == copy && -f $work/here/ctrl.txt && -f $work/from/ctrl.txt ]] \
    && pass "Ctrl held copies" \
    || fail "Ctrl drop: began '$began', peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in only.txt 400 300 none copy-only
[[ $began == began && $said == copy && -f $work/here/only.txt && -f $work/from/only.txt ]] \
    && pass "a source that only copies is copied from, never moved" \
    || fail "copy-only drop: began '$began', peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

# GTK itself drops the drag when Shift asks for a move the source does not
# offer (a GTK target gets nothing either): what counts is that the file stays.
drag_in shift.txt 400 300 shift copy-only
[[ $began == began && $said != move && -f $work/from/shift.txt ]] \
    && pass "Shift does not move from a source that only copies" \
    || fail "copy-only Shift drop: began '$began', peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

# A source that only moves: Lumen runs the move itself and the source deletes
# nothing. This cannot tell what Lumen answered: GTK 3 takes any XdndFinished
# as success and tells the app nothing of its action, so a Finished "move" and
# a Finished with no action look the same here. What the source is told on the
# wire, "not performed" and never "move", is pinned by the unit tests of
# x11_dnd.rs.
drag_in mover.txt 400 300 none move-only
[[ $began == began && -f $work/here/mover.txt ]] && ! grep -qx delete "$work/said-mover.txt" \
    && pass "a source that only moves has its file moved by Lumen and deletes nothing (its Finished action: unit tests)" \
    || fail "move-only drop: began '$began', peer said '$said' ($(tr '\n' ' ' <"$work/said-mover.txt")), here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in bar.txt 400 45 none
[[ $began == began && $said == none && ! -e $work/here/bar.txt && -f $work/from/bar.txt ]] \
    && pass "the toolbar takes no drop" \
    || fail "toolbar drop: began '$began', peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

# Closed as a window manager closes it: Lumen stops its X11 thread and exits.
asked=$(python3 "$peer" close)
for _ in $(seq 50); do kill -0 "$lumen_pid" 2>/dev/null || break; sleep 0.1; done
if kill -0 "$lumen_pid" 2>/dev/null; then
    fail "Lumen did not exit within 5 s of being asked to close ($asked asked)"
    stop_lumen
else
    wait "$lumen_pid" && status=0 || status=$?
    [[ $asked == 1 && $status == 0 ]] && pass "Lumen closes cleanly" || fail "close: $asked asked, exit status $status"
fi

# Drag out: Lumen shows one folder with one file, shrunk so the peer's target
# fits beside it (there is no window manager to place the windows).
mkdir -p "$work/out"
echo "out" >"$work/out/out.txt"
out_hash=$(sha256sum <"$work/out/out.txt")
start_lumen "$work/out"
lumen_id=$(xdotool search --onlyvisible --pid "$lumen_pid" | head -n1)
if [[ -n $lumen_id ]]; then
    xdotool windowsize "$lumen_id" 600 500
    xdotool windowmove "$lumen_id" 0 0
    sleep 0.5
else
    fail "Lumen's window could not be found to shrink"
fi

drag_out out.txt drop
if [[ $lines == *over* ]] && [[ $lines == *"file://$work/out/out.txt"* ]] && [[ -f $work/out/out.txt ]]; then
    pass "a drag out of Lumen lands on another app as a file URI, and Lumen keeps it"
else
    fail "drag out: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

drag_out out.txt escape
if [[ $lines == *over* ]] && [[ $lines != *file://* ]] && [[ -f $work/out/out.txt ]]; then
    pass "Escape during a drag out gives the other app nothing, and Lumen keeps the file"
else
    fail "drag out with Escape: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

# The same session, after the Escape: the drag that follows still lands. A click
# on the name selects the row first, so this probes the drag out itself and not
# what Escape does to the list's selection.
xdotool mousemove 260 105 click 1
sleep 0.3
drag_out out.txt drop
if [[ $lines == *over* ]] && [[ $lines == *"file://$work/out/out.txt"* ]] && [[ -f $work/out/out.txt ]]; then
    pass "another drag out after an Escape, in the same session, lands on the other app"
else
    fail "drag out after Escape: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

# A target that takes only text is given the path as text, not a file list.
drag_out out.txt drop text-only
if [[ $lines == *over* ]] && [[ $lines == *"text $work/out/out.txt"* ]] && [[ $lines != *file://* ]] && [[ -f $work/out/out.txt ]]; then
    pass "a target that only takes text is given the path as text, and Lumen keeps the file"
else
    fail "drag out to a text-only target: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

# A target that refuses: nothing is dropped, nothing is lost.
drag_out out.txt drop refuse
if [[ $lines == *over* ]] && [[ $lines != *drop* ]] && [[ $lines != *file://* ]] && [[ -f $work/out/out.txt ]]; then
    pass "a target that refuses the drag out gets no drop, and Lumen keeps the file"
else
    fail "drag out to a refusing target: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

# Let go over nothing: no window takes it, Lumen keeps the file and goes on.
drag_out_to_nothing out.txt
if [[ -f $work/out/out.txt ]] && kill -0 "$lumen_pid" 2>/dev/null; then
    pass "a drag out let go over nothing leaves the file where it is, and Lumen goes on"
else
    fail "drag out over nothing: Lumen alive: $(kill -0 "$lumen_pid" 2>/dev/null && echo yes || echo no), Lumen: $(ls "$work/out")"
fi

# And the session still works after it.
xdotool mousemove 260 105 click 1
sleep 0.3
drag_out out.txt drop
if [[ $lines == *"file://$work/out/out.txt"* ]]; then
    pass "a drag out after one let go over nothing still lands on the other app"
else
    fail "drag out after one over nothing: peer target said '$lines', Lumen: $(ls "$work/out")"
fi

# Whatever the targets did, the file is byte for byte what it was.
if [[ $(sha256sum <"$work/out/out.txt") == "$out_hash" ]]; then
    pass "the file dragged out is unchanged, byte for byte, after every drag"
else
    fail "the file dragged out changed: $(cat "$work/out/out.txt")"
fi
stop_lumen

# The Trash: nothing is dropped into it, even with it on screen.
mkdir -p "$HOME/.local/share/Trash/files"
start_lumen "$HOME/.local/share/Trash/files"
drag_in trash.txt 400 300 none
[[ $began == began && $said == none && -f $work/from/trash.txt && ! -e $HOME/.local/share/Trash/files/trash.txt ]] \
    && pass "the Trash takes no drop" \
    || fail "Trash drop: began '$began', peer said '$said', from: $(ls "$work/from"), trash: $(ls "$HOME/.local/share/Trash/files")"
stop_lumen

if [[ -s $work/lumen.log ]]; then
    echo "--- lumen log"
    cat "$work/lumen.log"
fi
exit "$failed"
