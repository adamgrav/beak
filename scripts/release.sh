#!/bin/sh
# Makes what people download in target/releases/VERSION out of target/Beak.app: signed, checked by
# Apple, and signed again for the updater. Publishes nothing.
#
#     scripts/release.sh             sends the app and the disk image to Apple
#     scripts/release.sh rehearse    does all but that, in target/rehearsal/VERSION
#
# If it is interrupted, or Apple takes long, it goes on from there when it is run again.
set -eu
cd "$(dirname "$0")/.."
rehearse=
case "${1-}" in
rehearse) rehearse=1 ;;
"") ;;
*)
    echo "Usage: $0 [rehearse]" >&2
    exit 2
    ;;
esac
profile=${NOTARY_PROFILE:-apple-notary}
version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "target/Beak.app/Contents/Info.plist")
commit=$(git rev-parse --short=12 HEAD)
if [ -z "$rehearse" ] && [ -n "$(git status --porcelain)" ]; then
    echo "Commit everything first, for the release to be of a commit" >&2
    exit 1
fi
identity=${CODESIGN_IDENTITY:-$(/usr/bin/security find-identity -v -p codesigning |
    awk '/"Developer ID Application: / { print $2 }')}
if [ "$(echo "$identity" | wc -w)" -ne 1 ]; then
    echo "Name one Developer ID Application certificate in CODESIGN_IDENTITY" >&2
    exit 1
fi

# Nix has its own xcrun, and points DEVELOPER_DIR at its own SDK.
apple() {
    /usr/bin/env -u DEVELOPER_DIR -u SDKROOT /usr/bin/xcrun "$@"
}

sign() {
    if [ -n "$rehearse" ]; then
        /usr/bin/codesign --force --sign "$identity" --timestamp=none "$@"
    else
        /usr/bin/codesign --force --sign "$identity" --timestamp "$@"
    fi
}

# Has Apple check the file $1, and attaches the answer to $2. $3 is what it is called here.
notarize() {
    [ -z "$rehearse" ] || return 0
    if [ ! -s "$work/$3.id" ]; then
        apple notarytool submit "$1" --keychain-profile "$profile" --output-format json >"$work/$3.json"
        /usr/bin/plutil -extract id raw "$work/$3.json" >"$work/$3.new"
        mv "$work/$3.new" "$work/$3.id"
    fi
    id=$(cat "$work/$3.id")
    echo "Waiting for Apple to check the $3 ($id)"
    # Fails as well if Apple refuses it, which the status tells from a wait that was too long.
    apple notarytool wait "$id" --keychain-profile "$profile" --timeout 30m \
        --output-format json >"$work/$3.json" || true
    status=$(/usr/bin/plutil -extract status raw "$work/$3.json" 2>/dev/null || true)
    case $status in
    Accepted) ;;
    Invalid | Rejected)
        apple notarytool log "$id" --keychain-profile "$profile" >&2
        exit 1
        ;;
    *)
        echo "Apple is not done yet. Run this again later to go on." >&2
        exit 1
        ;;
    esac
    apple stapler staple -q "$2"
}

if [ -n "$rehearse" ]; then
    work=target/releasing/rehearsal
    out=target/rehearsal/$version
    rm -rf "$work"
else
    work=target/releasing/$version-$commit
    out=target/releases/$version
fi
if [ -e "$out" ] && [ -z "$rehearse" ]; then
    echo "$out is there already" >&2
    exit 1
fi
mkdir -p "$work"
app="$work/Beak.app"
zip=Beak-$version.zip
image=Beak-$version.dmg

if [ ! -e "$work/signed" ]; then
    rm -rf "$app"
    /usr/bin/ditto "target/Beak.app" "$app"
    sign --options runtime --entitlements packages/beak/bundle/entitlements.plist "$app"
    /usr/bin/codesign --verify --deep --strict "$app"
    /usr/bin/ditto -c -k --keepParent "$app" "$work/app.zip"
    touch "$work/signed"
fi
if [ ! -s "$work/$image" ]; then
    notarize "$work/app.zip" "$app" app
    scripts/dmg/build.sh "$app" "$work/new.dmg"
    sign --identifier io.github.adamgrav.Beak.dmg "$work/new.dmg"
    mv "$work/new.dmg" "$work/$image"
fi
notarize "$work/$image" "$work/$image" "disk image"

# The updater takes the same app out of an archive.
rm -rf "$work/out" "$work/check"
mkdir -p "$work/out" "$work/check/mount"
/usr/bin/ditto -c -k --keepParent "$app" "$work/out/$zip"
cp "$work/$image" "$work/out/"
blood run update_sign.main --release -- sign "$work/out"
(cd "$work/out" && /usr/bin/shasum -a 256 "$image" "$zip" latest.json >SHA256SUMS)

# As they arrive at someone else's.
/usr/bin/ditto -x -k "$work/out/$zip" "$work/check"
/usr/bin/hdiutil attach "$work/out/$image" -readonly -nobrowse -noautoopen -mountpoint "$work/check/mount" -quiet
trap '/usr/bin/hdiutil detach "$work/check/mount" -quiet' EXIT
for copy in "$work/check/Beak.app" "$work/check/mount/Beak.app"; do
    diff -qr "$app" "$copy"
    /usr/bin/codesign --verify --deep --strict "$copy"
    if [ -z "$rehearse" ]; then
        apple stapler validate -q "$copy"
        /usr/sbin/spctl --assess --type execute "$copy"
    fi
done
if [ -z "$rehearse" ]; then
    apple stapler validate -q "$work/out/$image"
    /usr/sbin/spctl --assess --type open --context context:primary-signature "$work/out/$image"
    git rev-parse HEAD >"$work/out.commit"
fi

mkdir -p "$(dirname "$out")"
[ -z "$rehearse" ] || rm -rf "$out"
mv "$work/out" "$out"
[ -n "$rehearse" ] || mv "$work/out.commit" "$out.commit"
echo "Made $out"

# Keep duplicate release bundles out of Finder’s Open With list.
/usr/bin/hdiutil detach "$work/check/mount" -quiet
trap - EXIT
rm -rf "$work"
