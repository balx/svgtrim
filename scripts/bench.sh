#!/usr/bin/env bash
# Benchmarks svgtrim against svgo 4.1.0 with hyperfine.
# Run inside the Nix dev shell: nix develop -c scripts/bench.sh
# Corpora are expected under $CACHE; scripts/compat.sh downloads them
# (SKIP_WIKIMEDIA=1 is enough for this script).
set -euo pipefail
CACHE=${CACHE:-$HOME/.cache/svgtrim}
SVGO_VERSION=4.1.0
ROOT=$(cd "$(dirname "$0")/.." && pwd)
FAST="$ROOT/target/release/svgtrim"
OUT=${OUT:-$CACHE/bench-results}
mkdir -p "$OUT"

cargo build --release --quiet --manifest-path "$ROOT/Cargo.toml"
if [ ! -x "$CACHE/ref/node_modules/.bin/svgo" ]; then
  mkdir -p "$CACHE/ref" && (cd "$CACHE/ref" && echo '{"private":true}' > package.json && npm install --silent "svgo@$SVGO_VERSION")
fi
SVGO="node $CACHE/ref/node_modules/svgo/bin/svgo.js"
$SVGO --version
$FAST --version

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work" # no svgo.config.* lookup surprises

ICON="$CACHE/corpus/simple-icons/package/icons/github.svg"
ICONS="$CACHE/corpus/simple-icons/package/icons"
SUITE="$CACHE/corpus/svgo-test-suite/svgo-test-suite"
LARGE=( # all inside svgo's test-suite archive, so CI needs no other downloads
  "$SUITE/oxygen-icons-5.116.0/scalable/devices/computer-laptop.svg"
  "$SUITE/oxygen-icons-5.116.0/scalable/status/weather-mist.svg"
  "$SUITE/oxygen-icons-5.116.0/scalable/devices/hidef/camera-photo.svg"
  "$SUITE/wikimedia-commons/Italy_-_Regions_and_provinces.svg"
)

echo "== single icon ($(wc -c < "$ICON") bytes)"
hyperfine -N --warmup 5 --runs 30 --export-markdown "$OUT/icon.md" \
  -n "svgtrim" "$FAST -q $ICON -o $work/a.svg" \
  -n "svgo $SVGO_VERSION" "$SVGO -q $ICON -o $work/b.svg"

n=$(ls "$ICONS" | wc -l | tr -d ' ')
echo "== in-process, no file I/O ($n icons, single thread)"
cargo build --release --quiet --example repeat --manifest-path "$ROOT/Cargo.toml"
hyperfine -N --warmup 1 --runs 10 --export-markdown "$OUT/inprocess.md" \
  -n "svgtrim (library)" "$ROOT/target/release/examples/repeat $ICONS 1" \
  -n "svgo $SVGO_VERSION (optimize())" "node $ROOT/scripts/svgo-inprocess.mjs $CACHE/ref/node_modules/svgo $ICONS"

echo "== folder ($n icons)"
hyperfine --warmup 1 --runs 5 --export-markdown "$OUT/folder.md" \
  --prepare "rm -rf $work/f1 $work/f2 $work/f3" -N \
  -n "svgtrim (all cores)" "$FAST -q -f $ICONS -o $work/f1" \
  -n "svgtrim -j 1" "$FAST -q -j 1 -f $ICONS -o $work/f2" \
  -n "svgo $SVGO_VERSION" "$SVGO -q -f $ICONS -o $work/f3" \
  -n "cp -R (file I/O floor)" "cp -R $ICONS $work/f3"

for f in "${LARGE[@]}"; do
  name=$(basename "$f" .svg)
  echo "== large: $name ($(wc -c < "$f") bytes)"
  hyperfine -N --warmup 1 --runs 5 --export-markdown "$OUT/large-$name.md" \
    -n "svgtrim" "$FAST -q $f -o $work/l1.svg" \
    -n "svgo $SVGO_VERSION" "$SVGO -q $f -o $work/l2.svg"
  cmp "$work/l1.svg" "$work/l2.svg" && echo "outputs identical"
done
