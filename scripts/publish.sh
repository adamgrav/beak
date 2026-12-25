#!/bin/sh
# Publishes target/releases/VERSION on GitHub, where people download it and Beak looks for updates.
set -eu
cd "$(dirname "$0")/.."
version=$(cargo pkgid -p beak | sed 's/.*[#@]//')
files=target/releases/$version
notes=docs/releases/$version.md
repo=adamgrav/beak
commit=$(cat "$files.commit")
[ -s "$notes" ] || { echo "Write $notes first" >&2; exit 1; }
(cd "$files" && /usr/bin/shasum -a 256 -c SHA256SUMS)
passed=$(gh api "repos/$repo/commits/$commit/check-runs" \
    --jq '[.check_runs[] | select(.name == "check" and .conclusion == "success")] | length')
if [ "$passed" = 0 ]; then
    echo "$commit is not on GitHub, or did not pass its check there" >&2
    exit 1
fi
# Under a name that stays the same, for links to the latest release, such as the one on countermatter.com.
cp "$files/Beak-$version.dmg" "$files/Beak.dmg"
gh release create "v$version" --repo "$repo" --target "$commit" --title "Beak $version" \
    --notes-file "$notes" "$files"/*
