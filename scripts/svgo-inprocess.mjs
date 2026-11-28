// In-process throughput: optimize every *.svg in a directory once with svgo's
// optimize() (no file output). Pairs with `cargo run --release --example repeat -- <dir> 1`.
// Usage: node scripts/svgo-inprocess.mjs <path-to-svgo-package> <dir>
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const [svgoDir, dir] = process.argv.slice(2);
const { optimize } = await import(pathToFileURL(path.join(svgoDir, 'lib/svgo-node.js')));
const inputs = fs.readdirSync(dir).filter((f) => f.endsWith('.svg')).sort().map((f) => fs.readFileSync(path.join(dir, f), 'utf8'));
for (const d of inputs) optimize(d, {});
