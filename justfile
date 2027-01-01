app := "target/Beak.app"

default:
    @just --list

# Private comparison app with its own profile, signed only for this computer
review dir="target/review": platform
    python3 scripts/review.py "{{ absolute_path(dir) }}"

# Isolated replacement candidate with its own preferences and draft recovery
rc1 dir="target/rc1": platform
    python3 scripts/review.py --rc1 "{{ absolute_path(dir) }}"

# Build the small Apple CryptoKit adapters for release verification and signing
platform:
    @scripts/platform.sh

# Compare the menu order, shortcuts and owner routing with a Rust checkout
compare-commands rust:
    python3 scripts/compare-commands.py "{{ absolute_path(rust) }}"

# Open a repository in Beak
run repo=".": platform
    @mkdir -p target/release
    blood build beak.main --release -o target/release/beak
    target/release/beak "{{ absolute_path(repo) }}"

# Everything that has to pass before a commit
check: platform
    #!/bin/sh
    set -eu
    ls -d packages/* | xargs -n1 -P3 blood check
    # Warm the compiler's cache before testing the other packages in parallel.
    blood test packages/update-sign
    ls packages/*/src/*_tests.blood | cut -d/ -f1,2 | uniq | xargs -n1 -P3 blood test
    # The lexer generator is a separate package with its own compiler store.
    (cd packages/highlights/codegen && env -u BLOOD_DB blood test)
    /usr/bin/plutil -lint -s packages/beak/bundle/Info.plist packages/beak/bundle/entitlements.plist
    nixfmt --check flake.nix nix/*.nix

# Use Beak at random, looking for text that gets lost: `just simulate 500` starts at another trial
simulate start="100" runs="200": platform
    scripts/simulate.sh {{ start }} {{ runs }}

# Quit the built app as macOS does, and look whether its windows come back
quit: app
    scripts/quit.sh "{{ app }}"

# Measure startup and memory
bench repo=".": platform
    @mkdir -p target/release
    blood build beak.main --release -o target/release/beak
    python3 scripts/bench.py "{{ absolute_path(repo) }}"

# Copy Pierre's icons again, after changing their versions in scripts/icons
icons:
    cd scripts/icons && npm ci && node icons.mjs

# Compile the macOS app icon from its Icon Composer source, which needs Xcode 26 or later
app-icon:
    #!/bin/sh
    set -eu
    bundle=$PWD/packages/beak/bundle
    out=$PWD/target/app-icon
    rm -rf "$out"
    mkdir -p "$out"
    DEVELOPER_DIR=${XCODE:-/Applications/Xcode.app}/Contents/Developer /usr/bin/xcrun actool "$bundle/Beak.icon" \
        --compile "$out" --app-icon Beak --platform macosx --minimum-deployment-target 15.0 \
        --output-partial-info-plist "$out/partial.plist" \
        --output-format human-readable-text --errors --warnings
    cp "$out/Assets.car" "$out/Beak.icns" "$bundle/"

# Build the app, signed for this computer only unless CODESIGN_IDENTITY names a certificate
app: platform
    #!/bin/sh
    set -eu
    app="{{ app }}"
    bundle=packages/beak/bundle
    mkdir -p target/release
    blood build beak.main --release -o target/release/beak
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/bin"
    cp target/release/beak "$app/Contents/MacOS/"
    cp "$bundle/Assets.car" "$bundle/Beak.icns" "$app/Contents/Resources/"
    cp "$bundle/beak" "$app/Contents/Resources/bin/"
    python3 scripts/licences.py "$(dirname "$(realpath "$(command -v blood)")")" "$app/Contents/Resources/Licences.txt"
    version=$(sed -n 's/^    version: "\(.*\)"/\1/p' packages/beak/package.blood)
    sed "s/VERSION/$version/" "$bundle/Info.plist" >"$app/Contents/Info.plist"
    if /usr/bin/otool -L "$app/Contents/MacOS/beak" | grep /nix/store; then
        echo "The app would only run on this computer" >&2
        exit 1
    fi
    set -- --force --sign "${CODESIGN_IDENTITY:--}"
    if [ -n "${CODESIGN_IDENTITY-}" ]; then
        # What Apple asks of an app that others download.
        set -- "$@" --options runtime --timestamp=none --entitlements "$bundle/entitlements.plist"
    fi
    /usr/bin/codesign "$@" "$app"

# Build the disk image that people download, as target/Beak-VERSION.dmg
dmg: app
    scripts/dmg/build.sh

# Make the files of a release, which sends the app to Apple unless `how` is "rehearse"
release how="": check app
    scripts/release.sh {{ how }}

# Publish the signed release on GitHub
publish:
    scripts/publish.sh

# Install the app, and the beak command in a folder on the PATH
install bin="/usr/local/bin": app
    #!/bin/sh
    set -eu
    link="{{ bin }}/beak"
    app="/Applications/Beak.app"
    target=$app/Contents/Resources/bin/beak
    if [ -e "$link" ] && [ "$(readlink "$link")" != "$target" ]; then
        echo "$link is something else already" >&2
        exit 1
    fi
    rm -rf "$app"
    cp -R "{{ app }}" "$app"
    ln -sf "$target" "$link"
    echo "Installed $app and $link"
