#!/usr/bin/env bash
# Render every mismatching output (written by `corpus_diff ... <our-output-dir>`)
# and svgo's output for the same file with resvg, and compare the pixels.
# Usage: scripts/render-diff.sh <svgo-output-dir> <our-output-dir>
set -euo pipefail
ref=$1 ours=$2
tmp=$(mktemp -d)
same=0 differ=0
while IFS= read -r -d '' f; do
  rel=${f#"$ours"/}
  if resvg "$ref/$rel" "$tmp/a.png" 2>/dev/null && resvg "$f" "$tmp/b.png" 2>/dev/null && cmp -s "$tmp/a.png" "$tmp/b.png"; then
    same=$((same + 1))
  else
    differ=$((differ + 1))
    echo "RENDER-DIFF $rel"
  fi
done < <(find "$ours" -name '*.svg' -print0)
rm -rf "$tmp"
echo "render-identical: $same, render-different: $differ"
