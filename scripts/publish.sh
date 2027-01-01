#!/bin/sh
# Publishes target/releases/VERSION on GitHub, where people download it and Beak looks for updates.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^    version: "\(.*\)"/\1/p' packages/beak/package.blood)
test -n "$version"
files=target/releases/$version
notes=docs/releases/$version.md
repo=adamgrav/beak
commit=$(cat "$files.commit")
[ -s "$notes" ] || { echo "Write $notes first" >&2; exit 1; }
(cd "$files" && /usr/bin/shasum -a 256 -c SHA256SUMS)
remote_commit=$(gh api "repos/$repo/commits/$commit" --jq '.sha')
if [ "$remote_commit" != "$commit" ]; then
    echo "GitHub did not return the release commit $commit" >&2
    exit 1
fi
# Under a name that stays the same, for links to the latest release, such as the one on countermatter.com.
cp "$files/Beak-$version.dmg" "$files/Beak.dmg"
gh release create "v$version" --repo "$repo" --target "$commit" --title "Beak $version" \
    --notes-file "$notes" "$files"/*
