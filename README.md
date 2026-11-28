# svgtrim

[![CI](https://github.com/balx/svgtrim/actions/workflows/ci.yml/badge.svg)](https://github.com/balx/svgtrim/actions/workflows/ci.yml)

**Same output as [svgo](https://github.com/svg/svgo) 4.1.0, 7-22x faster per file from the command line.**

![svgtrim vs svgo benchmark](docs/bench.svg)

<sub>This chart was optimized by svgtrim.</sub>

svgtrim is a port of svgo (MIT) to Rust. It runs svgo's `preset-default` plugin pipeline and produces byte-identical output. It is a single static binary with no runtime dependencies (the shipped crate's `[dependencies]` is empty: the XML parser, CSS parser/minifier, selector engine, JS number formatting and CLI argument parsing are all hand-written ports).

Status: v0.1. Only svgo's default preset is implemented; see [Not supported yet](#not-supported-yet).

## Benchmarks

Apple M5 Pro (18 cores), macOS, `hyperfine -N`, svgo 4.1.0 on Node.js 24. The machine was not idle (load average 4-14 during the run), so treat the numbers as approximate; standard deviations are shown. Every benchmarked output was checked to be byte-identical to svgo's.

| Workload | svgtrim | svgo 4.1.0 | Speedup |
|---|---|---|---|
| One 822 B icon (`github.svg`), CLI | 13.1 ms ± 1.8 | 290.4 ms ± 39.7 | 22x |
| 4.2 MB `computer-laptop.svg` (oxygen icons), CLI | 65.3 ms ± 2.8 | 690.6 ms ± 53.6 | 10.6x |
| 2.6 MB `Florida_topographic_map-en.svg` (Wikimedia), CLI | 63.5 ms ± 1.4 | 670.2 ms ± 30.2 | 10.6x |
| 2.6 MB `Spectroscopy_overview.svg` (Wikimedia), CLI | 129.1 ms ± 1.7 | 991.1 ms ± 36.2 | 7.7x |
| Folder of 3472 icons (simple-icons), `-f dir -o out`, all cores | 212.0 ms ± 9.1 | 1539.7 ms ± 352.1 | 7.3x |
| Same folder, `-j 1` (single thread) | 909.3 ms ± 141.0 | 1539.7 ms ± 352.1 | 1.7x |
| Same 3472 icons in-process, no file I/O, single thread (library `optimize()` vs svgo `optimize()` in one Node process) | 402.9 ms ± 31.1 | 1265.8 ms ± 205.3 | 3.1x |

Where it is *not* dramatically faster, and why:

- **Small files in a long-running process.** Once V8 has warmed up, svgo spends about 0.3 ms per icon; svgtrim about 0.1 ms. If you already call svgo's `optimize()` in a warm Node process (bundler plugins), expect ~3x, not 20x. Most of the CLI speedup on small files is Node startup and module loading.
- **Single-threaded folder runs are I/O bound.** On the benchmark machine, `cp -R` of the same 3472-file folder took 953.2 ms ± 88.4, about as long as `svgtrim -j 1`. svgo also processes folders on one thread; svgtrim uses all cores by default.
- Peak memory is far lower (e.g. 30.9 MiB vs 357.2 MiB on the 4.2 MB file), which matters more than speed on CI runners.

Reproduce: `nix develop -c scripts/compat.sh` (downloads the corpora to `~/.cache/svgtrim`), then `nix develop -c scripts/bench.sh` (writes markdown tables to `~/.cache/svgtrim/bench-results`). The [Benchmark workflow](https://github.com/balx/svgtrim/actions/workflows/bench.yml) runs both on a GitHub runner, on every release and on demand, and posts the tables to the run summary.

## Compatibility

**svgo's plugin fixtures:** all 283 of svgo 4.1.0's fixtures for the 34 `preset-default` plugins pass, run the way svgo's own test runner runs them (pretty output, each plugin applied twice). Per plugin: cleanupAttrs 2/2, cleanupEnableBackground 5/5, cleanupIds 26/26, cleanupNumericValues 3/3, collapseGroups 14/14, convertColors 7/7, convertEllipseToCircle 1/1, convertPathData 40/40, convertShapeToPath 5/5, convertTransform 13/13, inlineStyles 28/28, mergePaths 12/12, mergeStyles 12/12, minifyStyles 11/11, moveElemsAttrsToGroup 7/7, moveGroupAttrsToElems 6/6, removeComments 3/3, removeDeprecatedAttrs 8/8, removeDesc 1/1, removeDoctype 1/1, removeEditorsNSData 2/2, removeEmptyAttrs 2/2, removeEmptyContainers 8/8, removeEmptyText 3/3, removeHiddenElems 19/19, removeMetadata 1/1, removeNonInheritableGroupAttrs 2/2, removeUnknownsAndDefaults 17/17, removeUnusedNS 7/7, removeUselessDefs 5/5, removeUselessStrokeAndFill 5/5, removeXMLProcInst 2/2, sortAttrs 4/4, sortDefsChildren 1/1.

**Differential test against svgo 4.1.0** (default config unless noted; "rejected" = both tools refuse the input with an error):

| Corpus | Files | Byte-identical |
|---|---|---|
| simple-icons | 3472 | 3472 (100%) |
| heroicons | 1288 | 1288 (100%) |
| oxygen-icons 5.116.0 | 4329 | 4329 (100%) |
| charm-icons 0.18.0 | 263 | 263 (100%) |
| W3C SVG 1.1 test suite | 526 | 526 (100%) |
| Wikimedia, very large (20-90 MB) | 7 | 7 (100%) |
| Wikimedia, large (1-10 MB) | 21 (1 rejected) | 20 (100%) |
| svgo test inputs, extracted ("edge") | 389 (5 rejected) | 384 (100%) |
| Generated fuzz inputs, 3 seeds | 12500 (7131 rejected) | 5369 (100%) |
| `--multipass --pretty` on W3C / simple-icons / edge | 4387 (5 rejected) | 4382 (100%) |
| `floatPrecision: 1` on W3C / simple-icons / edge | 4387 (5 rejected) | 4382 (100%) |

Where svgo throws on an input (for example a malformed selector in a `<style>`), svgtrim returns an error as well instead of producing different output.

Reproduce: `nix develop -c scripts/compat.sh` (downloads corpora and a pinned svgo 4.1.0 to `~/.cache/svgtrim`). `scripts/render-diff.sh` renders any mismatching outputs with resvg and compares pixels; with zero mismatches there is currently nothing to render.

## Install

Prebuilt binaries for macOS, Linux and Windows are on the [releases page](https://github.com/balx/svgtrim/releases/latest).

```sh
# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/balx/svgtrim/releases/latest/download/svgtrim-installer.sh | sh

# Windows (PowerShell)
powershell -ExecutionPolicy Bypass -c "irm https://github.com/balx/svgtrim/releases/latest/download/svgtrim-installer.ps1 | iex"

# from source
cargo install --git https://github.com/balx/svgtrim
```

## Usage

The CLI mirrors svgo's:

```sh
svgtrim in.svg -o out.svg
svgtrim -f icons/ -o icons-min/        # folder, uses all cores (-j N to limit)
svgtrim -r -f assets/                  # recursive, rewrite in place
cat in.svg | svgtrim -i - -o -         # stdin to stdout
svgtrim --multipass --pretty --indent 2 in.svg -o out.svg
svgtrim -p 2 in.svg -o out.svg         # float precision
svgtrim --config svgo.config.json in.svg -o out.svg
```

`--config` takes JSON with the same shape as the object exported by `svgo.config.js`:

```json
{
  "multipass": true,
  "js2svg": { "pretty": true, "indent": 2 },
  "plugins": [
    { "name": "preset-default", "params": { "overrides": { "convertColors": false, "cleanupIds": { "minify": false } } } },
    "sortAttrs"
  ]
}
```

As a library:

```rust
let config = svgtrim::Config::default();          // preset-default, like svgo
let out = svgtrim::optimize(svg_text, &config)?;  // Result<String, svgtrim::Error>

let json = svgtrim::json::parse(r#"{ "multipass": true }"#)?;
let config = svgtrim::Config::from_json(&json)?;
```

## Not supported yet

- Plugins outside `preset-default` (e.g. `removeDimensions`, `prefixIds`, `removeAttrs`) and custom JavaScript plugins.
- `svgo.config.js` / `.mjs` / `.cjs` loading and config auto-discovery; only JSON via `--config`.
- Regular expressions in config: `removeComments`' `preservePatterns` and `--exclude` match as plain substrings.
- svgo's CSS minifier (csso) uses css-tree's property grammar to decide some value rewrites; svgtrim uses tables generated from probing that grammar. These match on every corpus above but are an approximation for unusual properties.
- Trigonometry uses the platform's libm rather than V8's, so a last-digit difference in an arc/transform computation is possible in principle (none observed).
- Parse error positions do not account for entity expansion.

## Development

```sh
nix develop -c cargo test --release                         # unit tests + svgo plugin fixtures
nix develop -c cargo test --test fixtures -- --nocapture    # per-plugin fixture table
nix develop -c cargo clippy --all-targets -- -D warnings
nix develop -c scripts/compat.sh                            # differential test vs svgo 4.1.0
nix develop -c scripts/bench.sh                             # benchmarks
```

## License and credit

svgtrim is a port of [svgo](https://github.com/svg/svgo) (MIT, Copyright (c) Kir Belevich), including its plugins, its sax-based parser behaviour and the parts of csso and css-tree it depends on. svgo's copyright is kept in [LICENSE](LICENSE); other ported components are listed in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). The vendored svgo test fixtures in `tests/fixtures` carry svgo's MIT license.

Released under the MIT license.
