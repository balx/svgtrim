#!/usr/bin/env bash
# Differential test against svgo 4.1.0 over real-world corpora.
# Run inside the Nix dev shell: nix develop -c scripts/compat.sh
# Downloads go to $CACHE (default ~/.cache/svgtrim); nothing is vendored.
set -euo pipefail
CACHE=${CACHE:-$HOME/.cache/svgtrim}
SVGO_VERSION=4.1.0
ROOT=$(cd "$(dirname "$0")/.." && pwd)
C=$CACHE/corpus
mkdir -p "$C" "$CACHE/refout"

# reference svgo + its source (for the fixture-derived "edge" corpus)
[ -d "$CACHE/svgo" ] || git clone -q --depth 1 --branch "v$SVGO_VERSION" https://github.com/svg/svgo.git "$CACHE/svgo"
if [ ! -d "$CACHE/ref/node_modules/svgo" ]; then
  mkdir -p "$CACHE/ref" && (cd "$CACHE/ref" && echo '{"private":true}' > package.json && npm install --silent "svgo@$SVGO_VERSION")
fi

# corpora
if [ ! -d "$C/svgo-test-suite" ]; then
  curl -sSL -o "$C/svgo-test-suite.tar.gz" https://svg.github.io/svgo-test-suite/svgo-test-suite.tar.gz
  mkdir -p "$C/svgo-test-suite" && tar -xzf "$C/svgo-test-suite.tar.gz" -C "$C/svgo-test-suite"
fi
for pkg in simple-icons@16.38.1 heroicons@2.2.0; do
  name=${pkg%@*}
  if [ ! -d "$C/$name" ]; then
    (cd "$C" && npm pack --silent "$pkg" >/dev/null && mkdir -p "$name" && tar -xzf "$name"-*.tgz -C "$name")
  fi
done
# SKIP_WIKIMEDIA=1 skips the 21 extra Wikimedia downloads (CI runners get rate-limited).
if [ "${SKIP_WIKIMEDIA:-0}" != 1 ] && [ ! -d "$C/wm-large" ]; then
  mkdir -p "$C/wm-large"
  while IFS= read -r f; do
    # Wikimedia rate-limits busy IPs (e.g. CI runners) with small HTML error pages,
    # so retry, and refuse anything that is not actually an SVG.
    curl -fsSL --retry 6 --retry-delay 15 --retry-all-errors -A "svgtrim-compat/0.1" \
      -o "$C/wm-large/$f" "https://commons.wikimedia.org/wiki/Special:FilePath/$f"
    if ! head -c 4096 "$C/wm-large/$f" | grep -q "<svg"; then
      echo "error: $f did not download as an SVG (rate-limited?)" >&2
      rm -rf "$C/wm-large"
      exit 1
    fi
    sleep 3 # be polite to Wikimedia
  done < "$ROOT/scripts/wikimedia-large.txt"
fi
if [ ! -d "$C/wikimedia" ]; then # the suite's 20-90 MB maps, minus the one svgo can't finish
  mkdir -p "$C/wikimedia"
  for f in "$C"/svgo-test-suite/svgo-test-suite/wikimedia-commons/*.svg; do
    [ "$(basename "$f")" = 1_42_polytope_7-cube.svg ] || ln -sf "$f" "$C/wikimedia/"
  done
fi
[ -d "$C/edge" ] || node "$ROOT/scripts/make-edge.mjs" "$CACHE/svgo" "$C/edge"
W3C=$C/svgo-test-suite/svgo-test-suite/W3C_SVG_11_TestSuite/svg
[ -d "$C/fuzz" ] || node "$ROOT/scripts/make-fuzz.mjs" 42 2500 "$C/fuzz" "$C/edge" "$W3C"
[ -d "$C/fuzz2" ] || node "$ROOT/scripts/make-fuzz.mjs" 7 5000 "$C/fuzz2" "$C/edge" "$W3C"
[ -d "$C/fuzz3" ] || node "$ROOT/scripts/make-fuzz.mjs" 99 5000 "$C/fuzz3" "$C/simple-icons/package/icons" \
  "$C/heroicons/package/24/outline" "$C/svgo-test-suite/svgo-test-suite/charm-icons-0.18.0"

cargo build --release --quiet --example corpus_diff --manifest-path "$ROOT/Cargo.toml"
DIFF="$ROOT/target/release/examples/corpus_diff"
SUITE=$C/svgo-test-suite/svgo-test-suite
run() { # name dir [config]
  local name=$1 dir=$2 cfg=${3:-}
  local ref=$CACHE/refout${cfg:+-$(basename "$cfg" .json)}/$name
  [ -d "$ref" ] || node "$ROOT/scripts/svgo-ref.mjs" "$CACHE/ref/node_modules/svgo" "$dir" "$ref" ${cfg:+"$cfg"} >/dev/null
  CONFIG=$cfg "$DIFF" "$dir" "$ref" "$CACHE/ours/$name" 2>/dev/null | grep -v '^$'
}
run simple-icons "$C/simple-icons/package/icons"
run heroicons "$C/heroicons/package"
run w3c "$SUITE/W3C_SVG_11_TestSuite"
run charm "$SUITE/charm-icons-0.18.0"
run oxygen "$SUITE/oxygen-icons-5.116.0"
run wikimedia "$C/wikimedia"
[ -d "$C/wm-large" ] && run wm-large "$C/wm-large"
run edge "$C/edge"
run fuzz "$C/fuzz"
run fuzz2 "$C/fuzz2"
run fuzz3 "$C/fuzz3"
# non-default configs
mkdir -p "$CACHE/configs"
echo '{"multipass": true, "js2svg": {"pretty": true, "indent": 2}}' > "$CACHE/configs/multipass-pretty.json"
echo '{"floatPrecision": 1, "plugins": [{"name":"preset-default","params":{"overrides":{"cleanupIds":false,"convertPathData":{"floatPrecision":2}}}}]}' > "$CACHE/configs/prec1.json"
for cfg in multipass-pretty prec1; do
  for c in "w3c:$SUITE/W3C_SVG_11_TestSuite" "simple-icons:$C/simple-icons/package/icons" "edge:$C/edge"; do
    run "${c%%:*}" "${c#*:}" "$CACHE/configs/$cfg.json"
  done
done
