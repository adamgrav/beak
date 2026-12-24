#!/bin/sh
# Makes a disk image of an app, and checks it as it would arrive. Without arguments, it makes
# target/Beak-VERSION.dmg of target/Beak.app.
#
#     build.sh [APP IMAGE]
set -eu
cd "$(dirname "$0")/../.."
app=${1:-target/Beak.app}
version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
image=${2:-target/Beak-$version.dmg}
tools=$(nix build --no-link --print-out-paths .#dmg-tools)
fonts=$(cargo metadata --locked --format-version 1 | "$tools/bin/python3" -c '
import json, pathlib, sys
packages = json.load(sys.stdin)["packages"]
font = next(p for p in packages if p["name"] == "rune-text-fonts")
print(pathlib.Path(font["manifest_path"]).parent / "assets")')
work=$(mktemp -d "$PWD/target/dmg.XXXXXX")
trap 'rm -rf "$work"' EXIT

sed "s/VERSION/$version/" scripts/dmg/background.svg >"$work/background.svg"
for scale in 1 2; do
    "$tools/bin/resvg" --skip-system-fonts --use-fonts-dir "$fonts" --zoom $scale \
        "$work/background.svg" "$work/$scale.png"
    /usr/bin/sips -s format tiff "$work/$scale.png" --out "$work/$scale.tiff" >/dev/null
done
/usr/bin/tiffutil -cathidpicheck "$work/1.tiff" "$work/2.tiff" -out "$work/background.tiff" 2>/dev/null
rm -f "$image"
# Nix points these at its own SDK, which lacks a tool that this needs.
/usr/bin/env -u DEVELOPER_DIR -u SDKROOT "$tools/bin/python3" -I scripts/dmg/layout.py build "$app" "$work/background.tiff" "$image"
if [ -n "${CODESIGN_IDENTITY-}" ]; then
    /usr/bin/codesign --force --timestamp=none --sign "$CODESIGN_IDENTITY" \
        --identifier io.github.adamgrav.Beak.dmg "$image"
fi

/usr/bin/hdiutil verify "$image" -quiet
mkdir "$work/mount"
/usr/bin/hdiutil attach "$image" -readonly -nobrowse -noautoopen -mountpoint "$work/mount" -quiet
trap '/usr/bin/hdiutil detach "$work/mount" -quiet; rm -rf "$work"' EXIT
"$tools/bin/python3" -I scripts/dmg/layout.py verify "$work/background.tiff" "$work/mount"
diff -qr "$app" "$work/mount/Beak.app"
/usr/bin/codesign --verify --deep --strict "$work/mount/Beak.app"
echo "Made $image"
