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
