#!/usr/bin/env bash
# Copy, cut and paste of files between Lumen and another app through the X11
# clipboard, end to end, with no screen: Lumen runs as an X11 client on its own
# Xvfb, a small GTK 3 app (scripts/x11-clipboard-peer.py, GTK's own selection
# code, as Nautilus uses) is the other end, and xdotool presses the keys.
#
#   scripts/test-x11-clipboard.sh [path/to/lumen]      (default: target/debug/lumen)
#
# Into Lumen (a file copied on the peer is pasted and stays, a cut one is moved
# and leaves the clipboard, a list long enough to come in increments is pasted
# whole, a slow or later list and a held Ctrl+V move and paste nothing they
# should not), out of Lumen (the peer reads the exact x-special/gnome-copied-files
# and text/uri-list of Ctrl+C and Ctrl+X) and text put up after a copy (nothing
# is left to paste).
#
# Needs Xvfb, xdotool, python3 with GTK 3 (python3-gi, gir1.2-gtk-3.0) and an
# OpenGL driver Xvfb can use (Mesa). Exits non-zero when a case fails.
set -euo pipefail

lumen=$(realpath "${1:-target/debug/lumen}")
here_dir=$(realpath "$(dirname "$0")")
peer="$here_dir/x11-clipboard-peer.py"
# Only to wait for Lumen's window.
dnd_peer="$here_dir/x11-dnd-peer.py"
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
# The menu case types "paste" into the menu search.
export LC_ALL=C.UTF-8 LANGUAGE=en
unset WAYLAND_DISPLAY
# Lumen's settings and trash stay in the scratch directory.
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share"
mkdir -p "$HOME"

failed=0
pass() { echo "ok   - $1"; }
fail() { echo "FAIL - $1"; failed=1; }

# Runs "$@" until it succeeds, for up to 10 s.
wait_until() {
    for _ in $(seq 100); do
        "$@" && return 0
        sleep 0.1
    done
    return 1
}

# Starts Lumen on folder $1 and waits for its window.
start_lumen() {
    "$lumen" "$1" >>"$work/lumen.log" 2>&1 &
    lumen_pid=$!
    pids+=("$lumen_pid")
    python3 "$dnd_peer" wait-lumen "$lumen_pid" 20 || { echo "FAIL - Lumen's window did not come up"; cat "$work/lumen.log"; exit 1; }
    for _ in $(seq 100); do
        lumen_id=$(xdotool search --onlyvisible --pid "$lumen_pid" 2>/dev/null | head -n1 || true)
        [[ -n $lumen_id ]] && break
        sleep 0.1
    done
    [[ -n $lumen_id ]] || { echo "FAIL - Lumen has no visible window"; cat "$work/lumen.log"; exit 1; }
    # There is no window manager to give it the keyboard.
    xdotool windowfocus "$lumen_id"
    sleep 0.5
}

stop_lumen() {
    kill "$lumen_pid" 2>/dev/null || true
    for _ in $(seq 50); do
        kill -0 "$lumen_pid" 2>/dev/null || break
        sleep 0.1
    done
    if kill -0 "$lumen_pid" 2>/dev/null; then kill -9 "$lumen_pid" 2>/dev/null || true; fi
    wait "$lumen_pid" 2>/dev/null || true
}

press() {
    xdotool key --clearmodifiers "$1"
    sleep 0.4
}

# Shows folder $1 through the address bar.
go_to() {
    press ctrl+l
    press ctrl+a
    xdotool type --delay 10 "$1"
    sleep 0.2
    press Return
}

# own [--slow-targets|--slow-list|--hung-list SECONDS] MODE ARG...: a new peer takes the
# clipboard; its log is in $log.
own() {
    log=$(mktemp "$work/peer.XXXXXX")
    local slow=()
    if [[ $1 == --* ]]; then
        slow=("$1" "$2")
        shift 2
    fi
    local mode=$1
    shift
    python3 "$peer" own "${slow[@]}" "$mode" "$log" "$@" >>"$work/peer.err" 2>&1 &
    peer_pid=$!
    pids+=("$peer_pid")
    wait_until grep -qx owned "$log" || { echo "FAIL - the clipboard peer did not take the clipboard"; cat "$work/peer.err"; exit 1; }
}

# Waits until Lumen read the peer's list, and a moment for the frame to take it.
lumen_reads() {
    wait_until grep -qx "asked x-special/gnome-copied-files" "$log" || return 1
    sleep 0.5
}

# Whether the clipboard holds exactly the files $1 and $2 expect.
clipboard_is() {
    python3 "$peer" read "$work/read" 2>>"$work/peer.err" || return 1
    cmp -s "$work/read.gnome" "$1" && cmp -s "$work/read.uris" "$2"
}

count() { find "$1" -mindepth 1 -maxdepth 1 | wc -l; }
has_count() { (( $(count "$1") == $2 )); }

# Another app's copy, then cut, pasted by Lumen.
mkdir -p "$work/from" "$work/into"
echo copied >"$work/from/a file.txt"
echo moved >"$work/from/moved.txt"
start_lumen "$work/into"

own copy "$work/from/a file.txt"
lumen_reads || true
press ctrl+v
if wait_until test -f "$work/into/a file.txt" && [[ -f "$work/from/a file.txt" ]]; then
    pass "a file another app copied is pasted, and stays where it was"
else
    fail "paste of a copy: into: $(ls "$work/into"), from: $(ls "$work/from")"
fi

own cut "$work/from/moved.txt"
lumen_reads || true
press ctrl+v
if wait_until test -f "$work/into/moved.txt" && wait_until test ! -e "$work/from/moved.txt"; then
    pass "a file another app cut is moved by the paste"
else
    fail "paste of a cut: into: $(ls "$work/into"), from: $(ls "$work/from")"
fi
if wait_until grep -qx cleared "$log" && [[ $(python3 "$peer" owner) == no ]]; then
    pass "the cut leaves the clipboard once it is pasted"
else
    fail "after the cut was pasted: peer said '$(tr '\n' ' ' <"$log")', owner: $(python3 "$peer" owner)"
fi
stop_lumen

# Lumen's copy and cut, read by another app.
mkdir -p "$work/out"
echo out >"$work/out/my file.txt"
printf 'copy\nfile://%s/out/my%%20file.txt' "$work" >"$work/copy.gnome"
printf 'cut\nfile://%s/out/my%%20file.txt' "$work" >"$work/cut.gnome"
printf 'file://%s/out/my%%20file.txt\r\n' "$work" >"$work/expected.uris"
start_lumen "$work/out"
press ctrl+a
press ctrl+c
if wait_until clipboard_is "$work/copy.gnome" "$work/expected.uris"; then
    pass "what Lumen copies is read by another app"
else
    fail "Ctrl+C: gnome '$(cat "$work/read.gnome" 2>/dev/null)', uris '$(cat "$work/read.uris" 2>/dev/null)'"
fi
press ctrl+x
if wait_until clipboard_is "$work/cut.gnome" "$work/expected.uris"; then
    pass "what Lumen cuts is read by another app as cut"
else
    fail "Ctrl+X: gnome '$(cat "$work/read.gnome" 2>/dev/null)', uris '$(cat "$work/read.uris" 2>/dev/null)'"
fi

# Text put up after Lumen's copy: there is nothing left to paste.
mkdir -p "$work/empty"
press ctrl+a
press ctrl+c
own text "some text"
sleep 1
go_to "$work/empty"
press ctrl+v
sleep 1
if has_count "$work/empty" 0 && [[ -f "$work/out/my file.txt" ]]; then
    pass "text copied elsewhere replaces the files: nothing is pasted"
else
    fail "paste after text: empty: $(ls "$work/empty"), out: $(ls "$work/out")"
fi
# And the paste before this one did go to that folder: a new copy lands there.
own copy "$work/out/my file.txt"
lumen_reads || true
press ctrl+v
if wait_until test -f "$work/empty/my file.txt"; then
    pass "a copy made after the text is pasted again"
else
    fail "paste of a new copy: empty: $(ls "$work/empty")"
fi
stop_lumen

# A list too long for one property: GTK sends it in increments (past 256 KiB).
# Each ñ takes six bytes of it: long enough with few files, as each is a paste of its own.
mkdir -p "$work/big" "$work/bigger"
long=$(printf 'ñ%.0s' $(seq 120))
for i in $(seq -w 500); do : >"$work/big/$long-$i"; done
start_lumen "$work/bigger"
own copy "$work/big"/*
lumen_reads || true
press ctrl+v
# A paste a frame: a slow machine needs more than one wait_until for all of them.
for _ in $(seq 6); do wait_until has_count "$work/bigger" 500 && break; done
if has_count "$work/bigger" 500 && has_count "$work/big" 500; then
    pass "a list that comes in increments is pasted whole"
else
    fail "paste of 500 files: $(count "$work/bigger") arrived"
fi
stop_lumen

# A newer copy whose app is slow to answer must not leave Lumen's older cut to
# be pasted, nor be wiped by taking that cut off.
printf 'newer' >"$work/newer.txt"
printf 'copy\nfile://%s/newer.txt' "$work" >"$work/newer.gnome"
printf 'file://%s/newer.txt\r\n' "$work" >"$work/newer.uris"
for how in menu keys escape; do
    b1="$work/slow-$how"
    mkdir -p "$b1/out" "$b1/into"
    echo old >"$b1/out/old.txt"
    start_lumen "$b1/out"
    press ctrl+a
    press ctrl+x
    [[ $how == escape ]] || go_to "$b1/into"
    # Longer than the 4 s egui-winit waits for the text of a Ctrl+V.
    own --slow-targets 4.5 copy "$work/newer.txt"
    case $how in
    menu)
        press shift+F10
        xdotool type --delay 20 paste
        sleep 0.3
        press Return
        ;;
    keys) press ctrl+v ;;
    # The first Esc only drops what Ctrl+A picked.
    escape)
        press Escape
        press Escape
        ;;
    esac
    sleep 6
    if [[ -f "$b1/out/old.txt" && ! -e "$b1/into/old.txt" ]] && clipboard_is "$work/newer.gnome" "$work/newer.uris"; then
        pass "$how against a slow newer copy: nothing moved, the copy intact"
    else
        fail "$how against a slow copy: out: $(ls "$b1/out"), into: $(ls "$b1/into"), owner: $(python3 "$peer" owner)"
    fi
    stop_lumen
done

# A paste waiting for a slow list never takes a later one, also from an app
# that answers nothing else meanwhile (no text for egui-winit to wait for).
for how in slow hung; do
    later="$work/later-$how"
    mkdir -p "$later/from" "$later/into"
    echo a >"$later/from/a.txt"
    echo b >"$later/from/b.txt"
    start_lumen "$later/into"
    own "--$how-list" 3 cut "$later/from/a.txt"
    wait_until grep -qx "asked x-special/gnome-copied-files" "$log" || true
    press ctrl+v
    own cut "$later/from/b.txt"
    sleep 4
    if [[ -f "$later/from/a.txt" && -f "$later/from/b.txt" ]] && has_count "$later/into" 0; then
        pass "a paste waiting for a $how list is dropped when another takes its place"
    else
        fail "waiting paste ($how): from: $(ls "$later/from"), into: $(ls "$later/into")"
    fi
    stop_lumen
done

# A text field still pastes text: a folder's path into the path box goes there,
# which the file pasted next shows.
mkdir -p "$work/field/start" "$work/field/typed"
echo field >"$work/field/file.txt"
start_lumen "$work/field/start"
own text "$work/field/typed"
sleep 0.5
press ctrl+l
press ctrl+a
press ctrl+v
press Return
own copy "$work/field/file.txt"
lumen_reads || true
press ctrl+v
if wait_until test -f "$work/field/typed/file.txt" && has_count "$work/field/start" 0; then
    pass "text is pasted into the path box"
else
    fail "paste into the path box: typed: $(ls "$work/field/typed"), start: $(ls "$work/field/start")"
fi
stop_lumen

# A held Ctrl+V pastes once, also a copy of Lumen's, which is offered as text too.
# In its own folder each paste would add another copy.
mkdir -p "$work/held"
echo held >"$work/held/held.txt"
start_lumen "$work/held"
press ctrl+a
press ctrl+c
xdotool keydown ctrl keydown v
sleep 2
xdotool keyup v keyup ctrl
sleep 1
if has_count "$work/held" 2; then
    pass "a held Ctrl+V pastes once"
else
    fail "held Ctrl+V: $(($(count "$work/held") - 1)) copies"
fi
stop_lumen

if [[ -s $work/lumen.log ]]; then
    echo "--- lumen log"
    cat "$work/lumen.log"
fi
if [[ -s $work/peer.err ]]; then
    echo "--- peer errors"
    cat "$work/peer.err"
fi
exit "$failed"
