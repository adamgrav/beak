#!/bin/sh
# Asks the built app to quit as macOS does, twice, and looks whether its windows come back.
set -eu

app="$PWD/$1"
program="$app/Contents/MacOS/beak"
if pgrep -f "$program" >/dev/null; then
    echo "Quit Beak Blood first" >&2
    exit 1
fi
scratch=$(mktemp -d)
trap 'pkill -f "$program" || true; rm -rf "$scratch"' EXIT
mkdir "$scratch/one" "$scratch/two"
echo hello >"$scratch/file.txt"

# Waits up to ten seconds until the command after it succeeds.
soon() {
    for _ in $(seq 100); do
        if "$@"; then return; fi
        sleep 0.1
    done
    echo "Never came true: $*" >&2
    exit 1
}
kept() { [ "$(find "$scratch/state" -name 'window-*.json' | wc -l)" -eq 2 ]; }
gone() { ! pgrep -f "$program" >/dev/null; }
quit() { /usr/bin/osascript -e "tell application \"$app\" to quit"; }

mkdir "$scratch/state"
/usr/bin/open --env BEAK_STATE="$scratch/state" -a "$app" "$scratch/one"
sleep 2
/usr/bin/open -a "$app" "$scratch/two"
soon kept
for _ in 1 2; do
    quit
    soon gone
    kept || { echo "Windows were lost as the app quit" >&2; exit 1; }
    /usr/bin/open --env BEAK_STATE="$scratch/state" -a "$app"
    sleep 2
    soon kept
done
quit
soon gone
echo "The windows came back each time"
