// Builds the "edge" corpus: every input of svgo's own test fixtures
// (test/plugins/*.svg.txt and test/svgo/*.svg.txt, original part only) plus
// the loose *.svg files under test/, run through the default preset.
// Usage: node scripts/make-edge.mjs <svgo-checkout> <out-dir>
import fs from 'node:fs';
import path from 'node:path';

const [svgoDir, outDir] = process.argv.slice(2);
fs.mkdirSync(outDir, { recursive: true });
const test = path.join(svgoDir, 'test');
let n = 0;
for (const sub of ['plugins', 'svgo']) {
  for (const f of fs.readdirSync(path.join(test, sub)).filter((f) => f.endsWith('.svg.txt'))) {
    const text = fs.readFileSync(path.join(test, sub, f), 'utf8').trim().replaceAll('\r\n', '\n');
    const items = text.split(/\s*===\s*/);
    const original = (items.length === 2 ? items[1] : items[0]).split(/\s*@@@\s*/)[0];
    fs.writeFileSync(path.join(outDir, f.replace(/\.svg\.txt$/, '.svg')), original);
    n++;
  }
}
const walk = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? (e.name === 'regression' ? [] : walk(path.join(d, e.name))) : [path.join(d, e.name)]));
for (const f of walk(test).filter((f) => f.endsWith('.svg'))) {
  fs.copyFileSync(f, path.join(outDir, 'x-' + path.basename(f)));
  n++;
}
console.log(`edge: ${n} files`);
