// Reference outputs: optimize every *.svg under <in> with svgo's default
// preset (same as `svgo file.svg`), writing to the same relative path under
// <out>. Files svgo rejects get a `.error` file with the message instead.
// Usage: node scripts/svgo-ref.mjs <path-to-svgo-package> <in> <out> [config.json]
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const [svgoDir, inDir, outDir, configPath] = process.argv.slice(2);
const config = configPath ? JSON.parse(fs.readFileSync(configPath, 'utf8')) : {};
const { optimize } = await import(pathToFileURL(path.join(svgoDir, 'lib/svgo-node.js')));

const walk = (dir) =>
  fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    return e.isDirectory() ? walk(p) : e.name.toLowerCase().endsWith('.svg') ? [p] : [];
  });

let ok = 0, err = 0;
for (const file of walk(inDir)) {
  const rel = path.relative(inDir, file);
  const out = path.join(outDir, rel);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  try {
    const data = fs.readFileSync(file, 'utf8');
    fs.writeFileSync(out, optimize(data, { ...config, path: file }).data);
    ok++;
  } catch (e) {
    fs.writeFileSync(out + '.error', String(e && e.message));
    err++;
  }
}
console.log(`svgo: ${ok} optimized, ${err} errors`);
