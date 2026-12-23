default:
    @just --list

# Open a repository in Carbon
rune repo=".":
    cargo run --release -p carbon -- "{{ absolute_path(repo) }}"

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

# Build the native macOS app icon from its vector master
app-icon:
    #!/bin/sh
    set -eu
    assets=apps/rune/assets
    icons=target/Carbon.iconset
    mkdir -p "$icons"
    for size in 16 32 128 256 512; do
        resvg --width "$size" "$assets/Carbon.svg" "$icons/icon_${size}x${size}.png"
        resvg --width "$((size * 2))" "$assets/Carbon.svg" "$icons/icon_${size}x${size}@2x.png"
    done
    iconutil -c icns "$icons" -o "$assets/Carbon.icns"

# Build target/Carbon.app, signed for this computer only unless CODESIGN_IDENTITY names a certificate
app:
    #!/bin/sh
    set -eu
    cargo build --release -p carbon
    app=target/Carbon.app
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/bin"
    cp target/release/carbon "$app/Contents/MacOS/"
    cp apps/rune/assets/Carbon.icns "$app/Contents/Resources/"
    cp apps/rune/bundle/carbon "$app/Contents/Resources/bin/"
    version=$(cargo pkgid -p carbon | sed 's/.*[#@]//')
    sed "s/VERSION/$version/" apps/rune/bundle/Info.plist >"$app/Contents/Info.plist"
    # Nix's compiler links to its own copy of this library, which other computers don't have.
    main=$app/Contents/MacOS/carbon
    for lib in $(otool -L "$main" | awk '/\/nix\/store\/.*\/libiconv/ { print $1 }'); do
        install_name_tool -change "$lib" /usr/lib/libiconv.2.dylib "$main"
    done
    if otool -L "$main" | grep /nix/store; then
        echo "Carbon.app would only run on this computer" >&2
        exit 1
    fi
    /usr/bin/codesign --force --sign "${CODESIGN_IDENTITY:--}" "$app"

# Install Carbon.app, and the carbon command in a folder on the PATH
install bin="/usr/local/bin": app
    #!/bin/sh
    set -eu
    link="{{ bin }}/carbon"
    app=/Applications/Carbon.app
    target=$app/Contents/Resources/bin/carbon
    if [ -e "$link" ] && [ "$(readlink "$link")" != "$target" ]; then
        echo "$link is something else already" >&2
        exit 1
    fi
    rm -rf "$app"
    cp -R target/Carbon.app "$app"
    ln -sf "$target" "$link"
    echo "Installed $app and $link"
