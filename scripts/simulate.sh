#!/bin/sh
# Uses Beak at random, and checks that no text is lost:
#
#     simulate.sh START RUNS     so many trials of each model, from the one with the number START
#
# A trial that fails says what was done, and the same number does it again.
set -eu
cd "$(dirname "$0")/.."
start=${1:-100}
runs=${2:-200}
# Away from the settings and windows of whoever runs this.
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export BEAK_STATE="$scratch"
blood test packages/beak -k "keep all text" --seeds "$start:$runs"
# Git makes this one slow.
blood test packages/beak -k "staged and discarded" --seeds "$start:$((runs / 5))"
