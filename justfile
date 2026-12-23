default:
    @just --list

# Open a repository in the Rune app
rune repo=".":
    cargo run --release -p viewer-rune -- "{{ absolute_path(repo) }}"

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
