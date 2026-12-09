#!/usr/bin/env bash
# Drag and drop between Lumen and another app on X11, end to end, with no
# screen: Lumen runs as an X11 client on its own Xvfb, a small GTK 3 app
# (scripts/x11-dnd-peer.py, GTK's own XDND, as Nautilus uses) is the other end,
# and xdotool moves the pointer and holds the button.
#
#   scripts/test-x11-dnd.sh [path/to/lumen]      (default: target/debug/lumen)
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

# Waits until $1 holds a line, for up to 10 s.
wait_for() {
    for _ in $(seq 100); do
        [[ -s $1 ]] && return 0
        sleep 0.1
    done
    return 1
}

# Starts Lumen on folder $1 (its window opens at 0,0: there is no window manager).
start_lumen() {
    "$lumen" "$1" >"$work/lumen.log" 2>&1 &
    lumen_pid=$!
    pids+=("$lumen_pid")
    sleep 3
}

stop_lumen() {
    kill "$lumen_pid" 2>/dev/null || true
    wait "$lumen_pid" 2>/dev/null || true
}

# drag_in NAME DROP_X DROP_Y KEY [copy-only]: the peer drags a fresh file
# NAME from its folder onto Lumen at DROP_X,DROP_Y, KEY (or "none") held.
# Leaves what the peer reported in $said.
drag_in() {
    local name=$1 x=$2 y=$3 key=$4 mode=${5:-}
    local out="$work/said-$name"
    echo "$name" >"$work/from/$name"
    python3 "$peer" source "$work/from/$name" 800 100 "$out" $mode >"$work/peer.log" 2>&1 &
    local peer_pid=$!
    pids+=("$peer_pid")
    sleep 1.5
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
    said=none
    if wait_for "$out"; then said=$(head -n1 "$out"); fi
    wait "$peer_pid" 2>/dev/null || true
}

mkdir -p "$work/from" "$work/here/sub"
start_lumen "$work/here"

drag_in plain.txt 400 300 none
[[ $said == move && -f $work/here/plain.txt && ! -e $work/from/plain.txt ]] \
    && pass "a plain drop on the list moves the file into the folder on screen" \
    || fail "plain drop: peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in ctrl.txt 400 300 ctrl
[[ $said == copy && -f $work/here/ctrl.txt && -f $work/from/ctrl.txt ]] \
    && pass "Ctrl held copies" \
    || fail "Ctrl drop: peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in only.txt 400 300 none copy-only
[[ $said == copy && -f $work/here/only.txt && -f $work/from/only.txt ]] \
    && pass "a source that only copies is copied from, never moved" \
    || fail "copy-only drop: peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

# GTK itself drops the drag when Shift asks for a move the source does not
# offer (a GTK target gets nothing either): what counts is that the file stays.
drag_in shift.txt 400 300 shift copy-only
[[ $said != move && -f $work/from/shift.txt ]] \
    && pass "Shift does not move from a source that only copies" \
    || fail "copy-only Shift drop: peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

drag_in bar.txt 400 45 none
[[ $said == none && ! -e $work/here/bar.txt && -f $work/from/bar.txt ]] \
    && pass "the toolbar takes no drop" \
    || fail "toolbar drop: peer said '$said', here: $(ls "$work/here"), from: $(ls "$work/from")"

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
if [[ -s $work/lumen.log ]]; then
    echo "--- lumen log"
    cat "$work/lumen.log"
fi
exit "$failed"
