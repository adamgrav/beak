#!/bin/sh
# Link the immutable Rune sources into Cargo's workspace. The build directory
# also names that store path so a patch change cannot reuse an older build.
set -eu
cd "$(dirname "$0")/.."
if [ -z "${BEAK_RUNE-}" ] || [ ! -f "$BEAK_RUNE/crates/rune/Cargo.toml" ]; then
    echo "Enter the Beak development shell with nix develop first." >&2
    exit 1
fi
if [ "${1-}" = check ]; then
    current=$(nix build --no-link --print-out-paths .#rune)
    if [ "$current" != "$BEAK_RUNE" ]; then
        echo "Rune or its patches changed. Re-enter nix develop or reload direnv." >&2
        exit 1
    fi
fi
mkdir -p target
if [ -e target/rune ] && [ ! -L target/rune ]; then
    echo "Move target/rune aside so Beak can link to Rune." >&2
    exit 1
fi
if [ "$(readlink target/rune || true)" != "$BEAK_RUNE" ]; then
    ln -sfn "$BEAK_RUNE" target/rune
fi
