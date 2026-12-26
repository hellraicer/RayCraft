#!/usr/bin/env node
// RayCraft: generates THIRD_PARTY_LICENSES.txt from the lock files and the local caches.
// Nothing is downloaded or installed: Rust uses `cargo metadata --offline --locked`, npm reads
// package-lock.json plus the already installed node_modules. Run after `npm ci` and one cargo build.
//
//   node scripts/licenses/generate-third-party-licenses.mjs          # write
//   node scripts/licenses/generate-third-party-licenses.mjs --check  # only report, exit 1 on problems
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const OUT = join(ROOT, 'public', 'licenses', 'THIRD_PARTY_LICENSES.txt');
const OUT_JSON = join(ROOT, 'public', 'licenses', 'third-party-summary.json');
const CHECK = process.argv.includes('--check');

// Binaries we ship (app, thumbnail DLL) plus the headless tools that follow in a later release.
const CARGO_MANIFESTS = [
  'src-tauri/Cargo.toml',
  'rust/dragonfruit-voxl-thumbnail/windows-com/Cargo.toml',
  'rust/dragonfruit-cli/Cargo.toml',
  'rust/dragonfruit-mesh-repair/Cargo.toml',
  'rust/dragonfruit-hive-infill/Cargo.toml',
];
const TARGET = 'x86_64-pc-windows-msvc';
const LICENSE_FILE_RE = /^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$/i;

// Licences that are fine to combine with AGPL-3.0 (one-way compatible or permissive).
const OK = new Set([
  'MIT', 'MIT-0', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-2-Clause', 'BSD-3-Clause', '0BSD', 'ISC',
  'Zlib', 'Unlicense', 'CC0-1.0', 'BSL-1.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'MPL-2.0', 'LGPL-2.1-or-later',
  'LGPL-3.0', 'LGPL-3.0-only', 'LGPL-3.0-or-later', 'GPL-3.0', 'GPL-3.0-only', 'GPL-3.0-or-later', 'AGPL-3.0',
  'AGPL-3.0-only', 'AGPL-3.0-or-later', 'GPL-2.0-or-later', 'OFL-1.1', 'CC-BY-4.0', 'CC-BY-3.0', 'Python-2.0',
  'BlueOak-1.0.0', 'WTFPL', 'NCSA', 'CDLA-Permissive-2.0', 'bzip2-1.0.6', 'Zlib-acknowledgement', 'MIT-CMU',
]);
// Licences that must never end up in an AGPL program.
const BAD_RE = /(GPL-2\.0(-only)?$|SSPL|BUSL|Commons-Clause|CC-BY-NC|CC-BY-ND|proprietary|UNLICENSED|EPL-1|CDDL|JSON\b)/i;

function spdxParts(expr) {
  return String(expr ?? '')
    .replace(/[()]/g, ' ')
    .split(/\s+(?:OR|AND)\s+|\s*\/\s*/)
    .map((s) => s.trim())
    .filter(Boolean);
}

function verdict(expr) {
  if (!expr) return 'UNKNOWN';
  const parts = spdxParts(expr);
  // "A OR B": one acceptable alternative is enough. "A AND B": all must be acceptable.
  const isOr = /\sOR\s|\//.test(expr) && !/\sAND\s/.test(expr);
  const okParts = parts.filter((p) => OK.has(p));
  const badParts = parts.filter((p) => BAD_RE.test(p));
  if (isOr) return okParts.length > 0 ? 'ok' : badParts.length ? 'INCOMPATIBLE' : 'REVIEW';
  if (badParts.length) return 'INCOMPATIBLE';
  return okParts.length === parts.length ? 'ok' : 'REVIEW';
}

function readLicenseFiles(dir) {
  if (!dir || !existsSync(dir)) return [];
  const out = [];
  for (const name of readdirSync(dir)) {
    if (!LICENSE_FILE_RE.test(name)) continue;
    const full = join(dir, name);
    try {
      if (!statSync(full).isFile()) continue;
      out.push({ name, text: readFileSync(full, 'utf8').replace(/\r\n/g, '\n').trim() });
    } catch { /* ignore unreadable */ }
  }
  return out;
}

function rustPackages() {
  const map = new Map();
  for (const rel of CARGO_MANIFESTS) {
    const manifest = join(ROOT, rel);
    const raw = execFileSync('cargo', ['metadata', '--format-version', '1', '--offline', '--locked',
      '--filter-platform', TARGET, '--manifest-path', manifest], { encoding: 'utf8', maxBuffer: 512 * 1024 * 1024 });
    const meta = JSON.parse(raw);
    for (const p of meta.packages) {
      if (!p.source) continue; // path crates belong to this repository
      const key = `${p.name}@${p.version}`;
      if (map.has(key)) continue;
      const dir = dirname(p.manifest_path);
      const files = readLicenseFiles(dir);
      if (p.license_file) {
        const lf = join(dir, p.license_file);
        if (existsSync(lf) && !files.some((f) => join(dir, f.name) === lf)) {
          files.push({ name: p.license_file, text: readFileSync(lf, 'utf8').replace(/\r\n/g, '\n').trim() });
        }
      }
      map.set(key, {
        eco: 'cargo', name: p.name, version: p.version,
        license: p.license ?? (p.license_file ? `see ${p.license_file}` : null),
        repo: p.repository ?? '', files,
      });
    }
  }
  return [...map.values()];
}

function npmPackages() {
  const lock = JSON.parse(readFileSync(join(ROOT, 'package-lock.json'), 'utf8'));
  const out = [];
  for (const [path, v] of Object.entries(lock.packages)) {
    if (!path || v.dev || v.link) continue; // root, dev-only, workspace links
    const name = v.name ?? path.replace(/^.*node_modules\//, '');
    const dir = join(ROOT, path);
    let license = v.license ?? null;
    let repo = '';
    const pj = join(dir, 'package.json');
    if (existsSync(pj)) {
      try {
        const j = JSON.parse(readFileSync(pj, 'utf8'));
        license = license ?? (typeof j.license === 'string' ? j.license : j.license?.type ?? null);
        repo = typeof j.repository === 'string' ? j.repository : j.repository?.url ?? '';
      } catch { /* ignore */ }
    }
    out.push({ eco: 'npm', name, version: v.version, license, repo, files: readLicenseFiles(dir), installed: existsSync(pj) });
  }
  return out;
}

// Known licences of packages whose metadata lacks the field (checked by hand from their sources).
const MANUAL = {
  'npm:easysax': 'MIT (LICENSE file of the package)',
  'npm:webgl-constants': 'MIT (LICENSE file of the package)',
  'npm:clipper-lib': 'BSL-1.0 (Boost Software License 1.0, header of clipper.js)',
};
const MANUAL_OVERRIDE = new Set(['npm:clipper-lib']);

const all = [...rustPackages(), ...npmPackages()].sort((a, b) =>
  a.eco.localeCompare(b.eco) || a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
for (const p of all) {
  const manual = MANUAL[`${p.eco}:${p.name}`];
  if (manual && (!p.license || MANUAL_OVERRIDE.has(`${p.eco}:${p.name}`))) p.license = manual;
  p.verdict = manual ? 'ok' : verdict(p.license);
}

const texts = new Map(); // hash -> { text, users[] }
for (const p of all) {
  for (const f of p.files) {
    const h = createHash('sha256').update(f.text).digest('hex').slice(0, 16);
    if (!texts.has(h)) texts.set(h, { text: f.text, users: [] });
    texts.get(h).users.push(`${p.name}@${p.version} (${f.name})`);
    f.hash = h;
  }
}

const problems = all.filter((p) => p.verdict !== 'ok');
const lines = [];
lines.push('RayCraft – third-party software / Drittanbieter-Software');
lines.push('=========================================================');
lines.push('');
lines.push('RayCraft is licensed under the GNU AGPL-3.0 (see LICENSE and NOTICE.md). It contains the');
lines.push('components listed below. Each keeps its own licence and copyright notices; the licence texts');
lines.push('found in the packages follow after the list (identical texts are printed once).');
lines.push('Generated from Cargo.lock / package-lock.json by scripts/licenses/generate-third-party-licenses.mjs.');
lines.push('Not covered here: development-only tools (tests, linters, bundlers) that are not shipped.');
lines.push('');
lines.push(`Rust crates: ${all.filter((p) => p.eco === 'cargo').length}   npm packages: ${all.filter((p) => p.eco === 'npm').length}`);
lines.push('');
for (const eco of ['cargo', 'npm']) {
  lines.push(eco === 'cargo' ? '--- Rust crates ---' : '--- npm packages (bundled into the user interface) ---');
  for (const p of all.filter((x) => x.eco === eco)) {
    const refs = p.files.map((f) => `[${f.hash}]`).join(' ');
    lines.push(`${p.name} ${p.version} – ${p.license ?? 'UNKNOWN'}${p.repo ? ` – ${p.repo}` : ''}${refs ? ` – ${refs}` : ''}`);
  }
  lines.push('');
}
lines.push('--- Other components ---');
lines.push('Microsoft Visual C++ Redistributable – installed by the setup only if missing; Microsoft licence terms.');
lines.push('Microsoft Edge WebView2 Runtime – provided by Windows / Microsoft; Microsoft licence terms.');
lines.push('NSIS (installer) and the InetC plug-in – zlib/libpng licence, see licenses/InetC.txt.');
lines.push('Selawik font (installer) – SIL Open Font License 1.1, see src-tauri/nsis/assets/fonts/selawik/LICENSE.txt.');
lines.push('TetGen – AGPL-3.0, rust/dragonfruit-tetgen/vendor/LICENSE. Encrust (Hive) – AGPL-3.0-only, rust/dragonfruit-hive-infill/.');
lines.push('Printer plug-ins in plugins/* – MIT, each with its own LICENSE file.');
lines.push('');
lines.push('Packages without a licence file in their published package (licence taken from their metadata;');
lines.push('see the project link for the full notice): ' + all.filter((p) => p.files.length === 0)
  .map((p) => `${p.name}@${p.version}`).join(', '));
lines.push('');
lines.push('=== Licence texts ===');
for (const [h, { text, users }] of texts) {
  lines.push('');
  lines.push(`----- [${h}] used by: ${users.slice(0, 12).join(', ')}${users.length > 12 ? `, … (${users.length} total)` : ''}`);
  lines.push(text);
}
lines.push('');

const summary = {
  generated: 'from lock files',
  counts: { cargo: all.filter((p) => p.eco === 'cargo').length, npm: all.filter((p) => p.eco === 'npm').length },
  licenses: Object.fromEntries(Object.entries(all.reduce((acc, p) => {
    const k = p.license ?? 'UNKNOWN'; acc[k] = (acc[k] ?? 0) + 1; return acc;
  }, {})).sort((a, b) => b[1] - a[1])),
  review: problems.map((p) => ({ eco: p.eco, name: p.name, version: p.version, license: p.license, verdict: p.verdict })),
  missingTexts: all.filter((p) => p.files.length === 0).map((p) => `${p.eco}:${p.name}@${p.version}`),
};

console.log(`cargo ${summary.counts.cargo}, npm ${summary.counts.npm}, distinct texts ${texts.size}, ` +
  `without text ${summary.missingTexts.length}, review ${problems.length}`);
for (const p of problems) console.log(`  ${p.verdict}: ${p.eco} ${p.name}@${p.version} – ${p.license}`);
if (CHECK) process.exit(problems.some((p) => p.verdict === 'INCOMPATIBLE') ? 1 : 0);
mkdirSync(dirname(OUT), { recursive: true });
writeFileSync(OUT, lines.join('\n'), 'utf8');
writeFileSync(OUT_JSON, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
console.log(`written ${OUT} (${Math.round(lines.join('\n').length / 1024)} KiB)`);
