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
# Each seed must produce 1,024 changes, checked in two panes against a plain string.
blood test packages/editor -k "1024 effective" --seeds "$start:$runs"
blood test packages/beak -k "keep all text" --seeds "$start:$runs"
blood test packages/beak -k "layout fits through" --seeds "$start:$runs"
# Git makes these slower.
git_runs=$((runs / 5))
if [ "$git_runs" -lt 1 ]; then git_runs=1; fi
blood test packages/beak -k "staged and discarded" --seeds "$start:$git_runs"
blood test packages/beak -k "worktrees keep each" --seeds "$start:$git_runs"
blood test packages/beak -k "file tree changes preserve" --seeds "$start:$git_runs"
blood test packages/beak -k "merges follow" --seeds "$start:$git_runs"
