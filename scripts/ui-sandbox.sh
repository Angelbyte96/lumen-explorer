#!/usr/bin/env bash
# Opens Lumen on a virtual screen, so an agent working on a remote session can
# use it as a person would: look at it, click, type and press keys.
#
#   scripts/ui-sandbox.sh start [path/to/lumen]   (default: builds target/debug/lumen)
#   scripts/ui-sandbox.sh shot                    a picture of Lumen; prints its path
#   scripts/ui-sandbox.sh screen <operation...>   any gentle-screen operation:
#       screen click <window> <x> <y>      x and y are pixels of the picture
#       screen type <window> "text"
#       screen key <window> ctrl+shift+n
#       screen windows
#   scripts/ui-sandbox.sh status
#   scripts/ui-sandbox.sh stop                    closes everything, deletes the sandbox
#
# Lumen gets its own X server, window manager, D-Bus, home and trash, and opens
# on a folder of sample files: your settings and your desktop stay out of it.
# It is not a jail: Lumen can still reach any path you navigate to.
#
# Needs Xvfb, openbox, dbus-daemon and gentle-screen, which comes with the
# Gentle Shell app: found in ~/Applications or PATH, or named by
# LUMEN_GENTLE_SHELL (the path to the gentle-shell-gpui binary).
set -euo pipefail

repo=$(realpath "$(dirname "$0")/..")
dir="${XDG_RUNTIME_DIR:-/tmp}/lumen-ui-$UID"

die() { echo "ui-sandbox: $1" >&2; exit 1; }
usage() { sed -n '2,/^set /{/^#/s/^# \{0,1\}//p}' "$0"; }

find_app() {
    local app=${LUMEN_GENTLE_SHELL:-}
    [[ -n $app ]] || app=$(printf '%s\n' "$HOME"/Applications/gentle-shell-gpui-*/gentle-shell-gpui | sort -V | tail -n 1)
    [[ -x $app ]] || app=$(command -v gentle-shell-gpui || true)
    [[ -n $app && -x $app ]] || die "gentle-shell-gpui not found: set LUMEN_GENTLE_SHELL to its path"
    echo "$app"
}

# Runs a command inside the sandbox. LUMEN_UI_SANDBOX marks its processes, so
# stop finds them all, and never a process that is not ours.
inside() {
    env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET \
        LUMEN_UI_SANDBOX="$dir" DISPLAY=":$(<"$dir/display")" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$dir/run/bus" \
        HOME="$dir/home" XDG_RUNTIME_DIR="$dir/run" TMPDIR="$dir/tmp" \
        XDG_CONFIG_HOME="$dir/home/.config" XDG_DATA_HOME="$dir/home/.local/share" \
        XDG_CACHE_HOME="$dir/home/.cache" XDG_STATE_HOME="$dir/home/.local/state" "$@"
}

# The same, in the background and free of this terminal.
background() {
    local log="$dir/$1.log"
    shift
    inside setsid "$@" </dev/null >"$log" 2>&1 &
}

screen() { inside "$(<"$dir/app")" --screen "$@"; }

sandbox_pids() {
    local environ
    for environ in /proc/[0-9]*/environ; do
        [[ -O $environ ]] || continue
        if grep -qzxF "LUMEN_UI_SANDBOX=$dir" "$environ" 2>/dev/null; then
            environ=${environ#/proc/}
            echo "${environ%/environ}"
        fi
    done
}

stop() {
    local pids signal
    for signal in TERM KILL; do
        for _ in $(seq 30); do
            pids=$(sandbox_pids)
            [[ -n $pids ]] || break 2
            # shellcheck disable=SC2086 # one word per pid
            kill -s "$signal" $pids 2>/dev/null || true
            sleep 0.1
        done
    done
    rm -rf "$dir"
}

# Waits up to 10 s for a command to succeed.
wait_for() {
    for _ in $(seq 100); do
        "$@" >/dev/null 2>&1 && return 0
        sleep 0.1
    done
    return 1
}

require_running() { [[ -f $dir/ready ]] || die "not running: scripts/ui-sandbox.sh start"; }

window_id() { screen windows --app lumen | grep -oE '"window":[0-9]+' | head -n 1 | cut -d: -f2; }

start() {
    local lumen=${1:-} app tool files="$dir/home/samples"
    [[ ! -e $dir ]] || die "already started: use it, or run scripts/ui-sandbox.sh stop"
    for tool in Xvfb openbox dbus-daemon; do
        command -v "$tool" >/dev/null || die "$tool not found: sudo apt install xvfb openbox dbus-daemon"
    done
    app=$(find_app)
    if [[ -z $lumen ]]; then
        (cd "$repo" && cargo build --locked) >&2
        lumen="$repo/target/debug/lumen"
    fi
    [[ -f $lumen && -x $lumen ]] || die "no Lumen at $lumen"
    lumen=$(realpath "$lumen")

    mkdir -m 700 "$dir"
    trap stop EXIT
    mkdir -m 700 "$dir/run"
    mkdir -p "$dir/tmp" "$dir/home/.config/lumen" "$files/folder/inner"
    echo "$app" >"$dir/app"
    # A release build opens Lumen Setup when there is no settings file yet.
    touch "$dir/home/.config/lumen/config"
    echo "hello" >"$files/note.txt"
    echo "inside" >"$files/folder/inner/deep.txt"
    echo "accents and spaces" >"$files/Canción número 1.txt"
    cp "$repo/README.md" "$files/readme.md"

    LUMEN_UI_SANDBOX="$dir" setsid Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp \
        3>"$dir/display" </dev/null >"$dir/xvfb.log" 2>&1 &
    wait_for grep -q . "$dir/display" || { cat "$dir/xvfb.log" >&2; die "Xvfb did not start"; }
    background dbus dbus-daemon --session --nofork --nopidfile --address="unix:path=$dir/run/bus"
    wait_for test -S "$dir/run/bus" || { cat "$dir/dbus.log" >&2; die "dbus-daemon did not start"; }
    background openbox openbox
    wait_for screen windows || { cat "$dir/openbox.log" >&2; die "openbox did not start"; }

    screen launch -- "$lumen" "$files" >"$dir/launch.log" 2>&1 || { cat "$dir/launch.log" >&2; die "Lumen did not open"; }
    touch "$dir/ready"
    trap - EXIT
    echo "window: $(window_id)"
    echo "files:  $files"
}

shot() {
    local window answer
    window=$(window_id) || true
    [[ -n $window ]] || die "Lumen has no window: it closed or crashed"
    answer=$(screen screenshot --window "$window") || die "$answer"
    sed -E 's/.*"path":"([^"]+)".*/\1/' <<<"$answer"
}

command=${1:-help}
shift || true
case $command in
    start) start "$@" ;;
    shot) require_running; shot ;;
    screen) require_running; screen "$@" ;;
    status) require_running; echo "window: $(window_id || true)"; echo "files:  $dir/home/samples" ;;
    stop) stop ;;
    help | -h | --help) usage ;;
    *) usage >&2; exit 2 ;;
esac
