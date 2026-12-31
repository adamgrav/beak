default:
    @just --list

# Verify the shell has the patches in this checkout, also after a branch change.
[private]
rune:
    @sh scripts/rune.sh check

# Open a repository in Beak
run repo=".": rune
    cargo run --locked --release -p beak -- "{{ absolute_path(repo) }}"

# Everything that has to pass before a commit
check: rune
    cargo fmt --check
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --workspace

# Use Beak at random, looking for text that gets lost
simulate *args: rune
    scripts/simulate.sh {{ args }}

# Measure startup and memory
bench repo=".": rune
    cargo build --locked --release
    python3 scripts/bench.py "{{ absolute_path(repo) }}"

# Copy Pierre's icons again, after changing their versions in scripts/icons
icons:
    cd scripts/icons && npm ci && node icons.mjs
    cargo fmt

# Compile the macOS app icon from its Icon Composer source, which needs Xcode 26 or later
app-icon:
    #!/bin/sh
    set -eu
    assets=$PWD/crates/beak/assets
    out=$PWD/target/app-icon
    rm -rf "$out"
    mkdir -p "$out"
    # Nix points DEVELOPER_DIR at its own SDK, which has no actool.
    DEVELOPER_DIR=${XCODE:-/Applications/Xcode.app}/Contents/Developer /usr/bin/xcrun actool "$assets/Beak.icon" \
        --compile "$out" --app-icon Beak --platform macosx --minimum-deployment-target 14.0 \
        --output-partial-info-plist "$out/partial.plist" \
        --output-format human-readable-text --errors --warnings
    cp "$out/Assets.car" "$out/Beak.icns" "$assets/"

# Build target/Beak.app, signed for this computer only unless CODESIGN_IDENTITY names a certificate
app: rune
    #!/bin/sh
    set -eu
    cargo build --locked --release -p beak
    app=target/Beak.app
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/bin"
    cp target/release/beak "$app/Contents/MacOS/"
    cp crates/beak/assets/Assets.car crates/beak/assets/Beak.icns "$app/Contents/Resources/"
    cp crates/beak/bundle/beak "$app/Contents/Resources/bin/"
    python3 scripts/licences.py "$app/Contents/Resources/Licences.txt"
    version=$(cargo pkgid -p beak | sed 's/.*[#@]//')
    sed "s/VERSION/$version/" crates/beak/bundle/Info.plist >"$app/Contents/Info.plist"
    # Nix's compiler links to its own copy of this library, which other computers don't have.
    main=$app/Contents/MacOS/beak
    for lib in $(otool -L "$main" | awk '/\/nix\/store\/.*\/libiconv/ { print $1 }'); do
        install_name_tool -change "$lib" /usr/lib/libiconv.2.dylib "$main"
    done
    if otool -L "$main" | grep /nix/store; then
        echo "Beak.app would only run on this computer" >&2
        exit 1
    fi
    set -- --force --sign "${CODESIGN_IDENTITY:--}"
    if [ -n "${CODESIGN_IDENTITY-}" ]; then
        # What Apple asks of an app that others download.
        set -- "$@" --options runtime --timestamp=none --entitlements crates/beak/bundle/entitlements.plist
    fi
    /usr/bin/codesign "$@" "$app"

# Build the disk image that people download, as target/Beak-VERSION.dmg
dmg: app
    scripts/dmg/build.sh

# Make the files of a release, which sends the app to Apple unless `how` is "rehearse"
release how="": check app
    scripts/release.sh {{ how }}

# Publish the files that `just release` made, with the notes in docs/releases
publish: rune
    scripts/publish.sh

# Install Beak.app, and the beak command in a folder on the PATH
install bin="/usr/local/bin": app
    #!/bin/sh
    set -eu
    link="{{ bin }}/beak"
    app=/Applications/Beak.app
    target=$app/Contents/Resources/bin/beak
    if [ -e "$link" ] && [ "$(readlink "$link")" != "$target" ]; then
        echo "$link is something else already" >&2
        exit 1
    fi
    rm -rf "$app"
    cp -R target/Beak.app "$app"
    ln -sf "$target" "$link"
    echo "Installed $app and $link"
