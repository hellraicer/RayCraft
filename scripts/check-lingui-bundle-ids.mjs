/**
 * Fails when the built frontend asks Lingui for a message id that no compiled
 * catalog has.
 *
 * The React Compiler (Babel) runs before the Lingui SWC macro. When it hoists
 * an interpolated expression into a temporary (`t225`), the macro names the
 * placeholder after that temporary, hashes "RayCraft {t225} or newer" instead
 * of "RayCraft {0} or newer", and the app shows the bare id ("nyRIIP"). Only
 * the bundle shows this, so this reads the bundle.
 *
 * Usage: node scripts/check-lingui-bundle-ids.mjs [chunkDir] [localesDir]
 * Defaults: .next/static/chunks, src/locales. Run after `next build`.
 */
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';

const require = createRequire(import.meta.url);
const chunkDir = path.resolve(process.argv[2] ?? '.next/static/chunks');
const localesDir = path.resolve(process.argv[3] ?? 'src/locales');

function listJs(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...listJs(full));
    else if (entry.name.endsWith('.js')) out.push(full);
  }
  return out;
}

const catalogs = {};
for (const file of fs.readdirSync(localesDir)) {
  if (file.endsWith('.js')) catalogs[file.slice(0, -3)] = require(path.join(localesDir, file)).messages;
}
const locales = Object.keys(catalogs);
if (!locales.includes('en')) throw new Error(`no en.js in ${localesDir}`);

// Lingui hash ids are 6 chars of [A-Za-z0-9_-]. The SWC plugin emits
// `{id:"xxxxxx"}` or `{id:"xxxxxx",values:{…}}`; other objects with an `id`
// (`{id:"delete",label:…}`) don't end or continue like that.
const pattern = /\{id:"([A-Za-z0-9_-]{6})"(?:\}|,values:\{([^}]*)\})/g;
const missing = new Map();
let total = 0;
const seen = new Set();
for (const file of listJs(chunkDir)) {
  const text = fs.readFileSync(file, 'utf8');
  for (const m of text.matchAll(pattern)) {
    const id = m[1];
    seen.add(id);
    const absent = locales.filter((l) => !(id in catalogs[l]));
    if (absent.length === 0) continue;
    if (!missing.has(id)) {
      missing.set(id, { file: path.relative(process.cwd(), file), absent, values: m[2] ?? '' });
    }
  }
}
total = seen.size;
for (const [id, info] of missing) {
  const where = info.absent.length === locales.length ? 'all locales' : info.absent.join(',');
  console.log(`MISSING ${id}  (${where})  ${info.file}${info.values ? `  values:{${info.values.slice(0, 60)}}` : ''}`);
}
console.log(`${missing.size === 0 ? 'ok' : 'FAIL'}: ${total} Lingui ids in bundle, ${missing.size} missing from catalogs (${locales.join(',')})`);
process.exit(missing.size === 0 ? 0 : 1);
