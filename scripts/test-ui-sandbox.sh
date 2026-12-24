#!/usr/bin/env bash
# Checks scripts/ui-sandbox.sh with a real Lumen: it opens, input reaches it,
# your settings stay untouched, and stop leaves nothing behind. Not in CI: it
# needs gentle-screen.
#
#   scripts/test-ui-sandbox.sh [path/to/lumen]      (default: target/debug/lumen)
set -euo pipefail

lumen=$(realpath "${1:-target/debug/lumen}")
ui="$(dirname "$0")/ui-sandbox.sh"
dir="${XDG_RUNTIME_DIR:-/tmp}/lumen-ui-$UID"
settings="${XDG_CONFIG_HOME:-$HOME/.config}/lumen/config"
[[ ! -e $dir ]] || { echo "a sandbox is already running: $ui stop"; exit 1; }
trap '"$ui" stop' EXIT

failed=0
check() {
    local name=$1
    shift
    if "$@" >/dev/null 2>&1; then echo "ok   - $name"; else echo "FAIL - $name"; failed=1; fi
}
refuses() { ! "$@"; }
# Lumen names the new folder in the language of the system, so count entries.
grows_past() { for _ in $(seq 50); do (( $(find "$files" -mindepth 1 -maxdepth 1 | wc -l) > $1 )) && return 0; sleep 0.1; done; return 1; }
appears() { for _ in $(seq 50); do [[ -e $1 ]] && return 0; sleep 0.1; done; return 1; }
settings_sum() { sha256sum "$settings" 2>/dev/null || echo none; }
no_processes() { ! grep -lzxF "LUMEN_UI_SANDBOX=$dir" /proc/[0-9]*/environ 2>/dev/null | grep -q .; }

before=$(settings_sum)
check "shot is refused before start" refuses "$ui" shot
check "start is refused without a Lumen, and leaves nothing" refuses "$ui" start /nonexistent
check "  no folder left" test ! -e "$dir"

out=$("$ui" start "$lumen")
window=$(sed -n 's/^window: //p' <<<"$out")
files=$(sed -n 's/^files:  //p' <<<"$out")
check "start names the window" test -n "$window"
check "a second start is refused" refuses "$ui" start "$lumen"
check "  and the first one still runs" "$ui" status
check "shot is a picture" test -s "$("$ui" shot)"

entries=$(find "$files" -mindepth 1 -maxdepth 1 | wc -l)
"$ui" screen key "$window" ctrl+shift+n >/dev/null
check "a key reaches Lumen: a new folder" grows_past "$entries"
"$ui" screen key "$window" ctrl+a >/dev/null
"$ui" screen type "$window" "Made by hand" >/dev/null
"$ui" screen key "$window" enter >/dev/null
check "typing reaches Lumen: the folder is renamed" appears "$files/Made by hand"

"$ui" stop
check "stop deletes the sandbox" test ! -e "$dir"
check "stop ends its processes" no_processes
check "stop again does nothing" "$ui" stop
check "your settings did not change" test "$before" = "$(settings_sum)"
exit "$failed"
