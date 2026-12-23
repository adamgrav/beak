default:
    @just --list

# Open a repository in Beak
rune repo=".":
    cargo run --release -p beak -- "{{ absolute_path(repo) }}"

# Open a repository in the Tauri app
tauri repo=".": web
    cargo run --release -p viewer-tauri -- "{{ absolute_path(repo) }}"

# Build the Tauri app's page
web:
    cd apps/tauri && ([ -d node_modules ] || npm ci) && npm run -s build

check: web
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cd apps/tauri && npm run -s check

# Compare startup and memory
bench repo=".": web
    cargo build --release
    python3 scripts/bench.py "{{ absolute_path(repo) }}"

# Rewrite the Rune app's copy of Pierre's icons
icons:
    node scripts/icons.mjs
    cargo fmt

# Compile the macOS app icon from its Icon Composer source, which needs Xcode 26 or later
app-icon:
    #!/bin/sh
    set -eu
    assets=$PWD/apps/rune/assets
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
app:
    #!/bin/sh
    set -eu
    cargo build --release -p beak
    app=target/Beak.app
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/bin"
    cp target/release/beak "$app/Contents/MacOS/"
    cp apps/rune/assets/Assets.car apps/rune/assets/Beak.icns "$app/Contents/Resources/"
    cp apps/rune/bundle/beak "$app/Contents/Resources/bin/"
    version=$(cargo pkgid -p beak | sed 's/.*[#@]//')
    sed "s/VERSION/$version/" apps/rune/bundle/Info.plist >"$app/Contents/Info.plist"
    # Nix's compiler links to its own copy of this library, which other computers don't have.
    main=$app/Contents/MacOS/beak
    for lib in $(otool -L "$main" | awk '/\/nix\/store\/.*\/libiconv/ { print $1 }'); do
        install_name_tool -change "$lib" /usr/lib/libiconv.2.dylib "$main"
    done
    if otool -L "$main" | grep /nix/store; then
        echo "Beak.app would only run on this computer" >&2
        exit 1
    fi
    /usr/bin/codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"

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
