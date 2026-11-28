// Deterministic mutation corpus (byte edits of seed SVGs) for differential
// testing of parser error handling and odd inputs.
// Usage: node scripts/make-fuzz.mjs <seed> <count> <out-dir> <src-dir>...
import fs from 'node:fs';
import path from 'node:path';

const [seedArg, countArg, outDir, ...srcDirs] = process.argv.slice(2);
let s = BigInt(seedArg) || 1n;
const rnd = (n) => {
  // xorshift64
  s ^= (s << 13n) & 0xffffffffffffffffn;
  s ^= s >> 7n;
  s ^= (s << 17n) & 0xffffffffffffffffn;
  return Number(s % BigInt(n));
};
const files = srcDirs.flatMap((d) => fs.readdirSync(d).filter((f) => f.endsWith('.svg')).sort().map((f) => path.join(d, f)))
  .filter((f) => fs.statSync(f).size < 200000);
const tokens = ['<', '>', '"', "'", '&', '/', '=', ' ', '\n', '-', '.', 'e', '1', '0', 'M', 'z', ';', ':', '{', '}', '(', ')', '#', ',', '!', '*', '[', ']', '%',
  '<!--', ']]>', '<![CDATA[', 'url(#a)', '@media ', '!important', 'px', '\\', 'rgb(', 'transform="', 'translate(', 'matrix(', ' a', 'C', 'Q', 'S', 'T', 'A', 'H', 'V']
  .map((t) => Buffer.from(t));
fs.mkdirSync(outDir, { recursive: true });
for (let i = 0; i < Number(countArg); i++) {
  let data = fs.readFileSync(files[rnd(files.length)]);
  const edits = 1 + rnd(4);
  for (let e = 0; e < edits && data.length > 0; e++) {
    const op = rnd(100);
    const pos = rnd(data.length);
    const tok = tokens[rnd(tokens.length)];
    if (op < 30) data = Buffer.concat([data.subarray(0, pos), tok, data.subarray(pos + 1)]);
    else if (op < 45) data = Buffer.concat([data.subarray(0, pos), data.subarray(pos + 1 + rnd(20))]);
    else if (op < 80) data = Buffer.concat([data.subarray(0, pos), tok, data.subarray(pos)]);
    else if (op < 88) data = data.subarray(0, pos);
    else {
      const j = rnd(data.length);
      data = Buffer.concat([data.subarray(0, pos), data.subarray(j, j + 1 + rnd(50)), data.subarray(pos)]);
    }
  }
  fs.writeFileSync(path.join(outDir, `f${String(i).padStart(5, '0')}.svg`), data.length ? data : '<svg/>');
}
console.log(`fuzz: ${countArg} files`);
