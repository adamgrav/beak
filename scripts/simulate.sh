#!/bin/sh
# Has Tear use Beak at random, and check that no text is lost. The arguments go to `tear test`,
# after the name of a model if only one is to run:
#   --runs 400 --seed 41              other trials
#   windows --replay TOKEN --twice    one that failed
set -eu
cd "$(dirname "$0")/.."
here=$PWD
# The program has to be of the same commit as the library.
tear=$(cargo metadata --locked --format-version 1 |
    python3 -c 'import json, sys; print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == "tear-host"))')
cargo build --quiet --release --locked --manifest-path "${tear%/crates/*}/Cargo.toml" \
    --target-dir "$here/target/tear-cli" -p tear-cli --bin tear
BEAK_TESTS=$(cargo test --locked --profile simulate -p beak --bin beak --no-run --message-format=json |
    python3 -c 'import json, sys; print([p for p in map(lambda l: json.loads(l).get("executable"), sys.stdin) if p][-1])')
export BEAK_TESTS

# Away from the settings and windows of whoever runs this.
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cat >"$scratch/host" <<'END'
#!/bin/sh
exec "$BEAK_TESTS" --exact simulate::serve --ignored --nocapture --test-threads=1
END
chmod +x "$scratch/host"
cd "$scratch"
# The first argument may name one of the models.
case ${1-} in
"" | -*) models="tabs windows changes layout tree conflicts worktrees" ;;
*) models=$1 && shift ;;
esac
# All at once, each in a folder of its own. What they say comes in order.
for model in $models; do
    # Git makes that one slow, and so does drawing everything until it is at rest.
    case $model in
    changes | tree | conflicts) runs=40 ;;
    layout | worktrees) runs=60 ;;
    *) runs=200 ;;
    esac
    [ $# -gt 0 ] && runs= || runs="--runs $runs"
    mkdir "$scratch/$model"
    # shellcheck disable=SC2086
    (
        HOME=$scratch/$model TMPDIR=$scratch/$model "$here/target/tear-cli/release/tear" \
            test --host "$scratch/host" --test "$model" --masks stop $runs "$@" \
            >"$scratch/$model.log" 2>&1 || touch "$scratch/failed"
    ) &
done
wait
for model in $models; do
    cat "$scratch/$model.log"
done
[ ! -e "$scratch/failed" ]
