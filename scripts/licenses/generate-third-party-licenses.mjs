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
      let files = readLicenseFiles(dir);
      // Crates from a git checkout (e.g. tauri-plugin) keep the licence files at
      // the workspace root: walk up to the checkout, never beyond it.
      if (files.length === 0 && String(p.source).startsWith('git+')) {
        for (let up = dirname(dir); up.includes(`${join('git', 'checkouts')}`) && up !== dirname(up); up = dirname(up)) {
          const found = readLicenseFiles(up);
          if (found.length) { files = found.map((f) => ({ ...f, name: `${f.name} (workspace root)` })); break; }
        }
      }
      if (p.license_file) {
        const lf = join(dir, p.license_file);
        if (existsSync(lf) && !files.some((f) => join(dir, f.name) === lf)) {
          files.push({ name: p.license_file, text: readFileSync(lf, 'utf8').replace(/\r\n/g, '\n').trim() });
        }
      }
      map.set(key, {
        eco: 'cargo', name: p.name, version: p.version,
        license: p.license ?? (p.license_file ? `see ${p.license_file}` : null),
        repo: p.repository ?? '', files, authors: (p.authors ?? []).join(', '), installed: true,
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
    let authors = '';
    const pj = join(dir, 'package.json');
    if (existsSync(pj)) {
      try {
        const j = JSON.parse(readFileSync(pj, 'utf8'));
        license = license ?? (typeof j.license === 'string' ? j.license : j.license?.type ?? null);
        repo = typeof j.repository === 'string' ? j.repository : j.repository?.url ?? '';
        authors = typeof j.author === 'string' ? j.author : j.author?.name ?? '';
      } catch { /* ignore */ }
    }
    out.push({ eco: 'npm', name, version: v.version, license, repo, authors, files: readLicenseFiles(dir), installed: existsSync(pj), optional: v.optional === true });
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

const everything = [...rustPackages(), ...npmPackages()].sort((a, b) =>
  a.eco.localeCompare(b.eco) || a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
// Optional npm packages for other systems (sharp, next-swc builds for macOS/Linux …)
// are in the lock file but not installed here, so they are not shipped either.
const notInstalled = everything.filter((p) => p.eco === 'npm' && !p.installed && p.optional);
const all = everything.filter((p) => !notInstalled.includes(p));
for (const p of all) {
  const manual = MANUAL[`${p.eco}:${p.name}`];
  if (manual && (!p.license || MANUAL_OVERRIDE.has(`${p.eco}:${p.name}`))) p.license = manual;
  p.verdict = manual ? 'ok' : verdict(p.license);
}

// --- Standard licence texts for packages that ship no licence file ----------
// Short texts are written out here (SPDX wording); long ones are read verbatim
// from a licence file of another local package. Every such text is marked as
// "standard text", with the copyright holder taken from the package metadata.
const MIT_TEXT = (holder) => `MIT License

Copyright (c) ${holder}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;
const BSD3_TEXT = (holder) => `BSD 3-Clause License

Copyright (c) ${holder}

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;
const BSL_TEXT = `Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.`;

// Long texts: first local licence file (sorted path) that starts with the marker.
const LONG_MARKERS = {
  'Apache-2.0': /^\s*Apache License\s+Version 2\.0, January 2004/,
  'MPL-2.0': /^\s*Mozilla Public License Version 2\.0/,
  'CC0-1.0': /^\s*Creative Commons Legal Code\s+CC0 1\.0 Universal/,
};
const longCache = new Map();
function canonicalText(id) {
  if (longCache.has(id)) return longCache.get(id);
  let found = null;
  const roots = [];
  const cargoHome = process.env.CARGO_HOME;
  if (cargoHome) {
    const reg = join(cargoHome, 'registry', 'src');
    if (existsSync(reg)) for (const idx of readdirSync(reg).sort()) roots.push(join(reg, idx));
  }
  roots.push(join(ROOT, 'node_modules'));
  outer: for (const r of roots) {
    if (!existsSync(r)) continue;
    for (const pkg of readdirSync(r).sort()) {
      for (const f of readLicenseFiles(join(r, pkg))) {
        if (LONG_MARKERS[id].test(f.text) && f.text.length > 4000) { found = f.text; break outer; }
      }
    }
  }
  longCache.set(id, found);
  return found;
}

function standardTexts(p) {
  const holder = p.authors?.trim() || `the authors of ${p.name}${p.repo ? ` (${p.repo})` : ''}`;
  const ids = [...new Set(spdxParts(String(p.license ?? '').replace(/^BSL$/, 'BSL-1.0').replace(/\s*\(.*$/, '')))];
  const out = [];
  for (const id of ids) {
    let text = null;
    if (id === 'MIT') text = MIT_TEXT(holder);
    else if (id === 'BSD-3-Clause') text = BSD3_TEXT(holder);
    else if (id === 'BSL-1.0') text = `Copyright (c) ${holder}\n\n${BSL_TEXT}`;
    else if (LONG_MARKERS[id]) {
      const t = canonicalText(id);
      if (t) text = `Copyright (c) ${holder}\n\n${t}`;
    }
    if (!text) continue;
    out.push({
      name: `standard ${id} text`,
      standard: true,
      text: `[Standard text of ${id}: ${p.name} ${p.version} ships no licence file. Copyright holder as named in its package metadata.]\n\n${text}`,
    });
  }
  return out;
}

for (const p of all) {
  if (p.files.length === 0) p.files = standardTexts(p);
}

// --- Components shipped with RayCraft that are not cargo/npm packages ------
const BUNDLED = [
  ...readdirSync(join(ROOT, 'plugins')).sort().filter((d) => existsSync(join(ROOT, 'plugins', d, 'LICENSE')))
    .map((d) => ({ label: `Printer plug-in plugins/${d}`, file: `plugins/${d}/LICENSE` })),
  { label: 'Selawik font (installer)', file: 'src-tauri/nsis/assets/fonts/selawik/LICENSE.txt' },
  { label: 'NSIS InetC plug-in (installer)', file: 'src-tauri/windows-resources/nsis-plugins/InetC.txt' },
  { label: 'Encrust / Hive infill (rust/dragonfruit-hive-infill)', file: 'rust/dragonfruit-hive-infill/NOTICE.md' },
  { label: 'Node.js runtime (Windows installer, headless\\node, MCP/API)', file: 'scripts/headless/node-LICENSE.txt' },
].filter((b) => existsSync(join(ROOT, b.file)));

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
  lines.push(eco === 'cargo' ? '--- Rust crates ---' : '--- npm packages (bundled into the user interface; a subset also into headless\\raycraft-headless.mjs) ---');
  for (const p of all.filter((x) => x.eco === eco)) {
    const refs = p.files.map((f) => `[${f.hash}]`).join(' ');
    lines.push(`${p.name} ${p.version} – ${p.license ?? 'UNKNOWN'}${p.repo ? ` – ${p.repo}` : ''}${refs ? ` – ${refs}` : ''}`);
  }
  lines.push('');
}
lines.push('--- Other components ---');
lines.push('Microsoft Visual C++ Redistributable – installed by the setup only if missing; Microsoft licence terms.');
lines.push('Microsoft Edge WebView2 Runtime – provided by Windows / Microsoft; Microsoft licence terms.');
lines.push('NSIS (installer) and the InetC plug-in – zlib/libpng licence (full text below and in licenses/InetC.txt).');
lines.push('Node.js (headless\\node\\node.exe, Windows installer only) – MIT licence of Node.js; its built-in libraries (V8, OpenSSL, ICU, libuv …) keep their own licences; their full texts are in the complete Node.js LICENSE of the shipped version, included below and as headless\\node\\LICENSE.txt (version in headless\\node\\SOURCE.txt).');
lines.push('TetGen – AGPL-3.0 (rust/dragonfruit-tetgen/vendor/LICENSE; same licence text as RayCraft, see LICENSE).');
lines.push('Components shipped with RayCraft, full texts in the next section: '
  + BUNDLED.map((b) => b.label).join('; ') + '.');
lines.push('');
const standardOnly = all.filter((p) => p.files.length > 0 && p.files.every((f) => f.standard));
lines.push('Packages whose published package contains no licence file: the STANDARD text of the licence named');
lines.push('in their metadata is printed for them, with the copyright holder from that metadata, and marked');
lines.push('"[Standard text of …]": ' + (standardOnly.map((p) => `${p.name}@${p.version}`).join(', ') || 'none'));
const stillMissing = all.filter((p) => p.files.length === 0);
if (stillMissing.length) {
  lines.push('No licence text could be found or derived for: ' + stillMissing.map((p) => `${p.name}@${p.version} (${p.license})`).join(', '));
}
lines.push('Listed in package-lock.json but not installed for this build (optional packages for other systems),');
lines.push('therefore not shipped: ' + (notInstalled.map((p) => `${p.name}@${p.version}`).join(', ') || 'none'));
lines.push('');
lines.push('=== Components shipped with RayCraft (full texts) ===');
for (const b of BUNDLED) {
  lines.push('');
  lines.push(`----- ${b.label} – ${b.file}`);
  lines.push(readFileSync(join(ROOT, b.file), 'utf8').replace(/\r\n/g, '\n').trim());
}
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
  standardTexts: all.filter((p) => p.files.length > 0 && p.files.every((f) => f.standard)).map((p) => `${p.eco}:${p.name}@${p.version}`),
  notInstalled: notInstalled.map((p) => `${p.eco}:${p.name}@${p.version}`),
  bundled: BUNDLED.map((b) => b.file),
};

console.log(`cargo ${summary.counts.cargo}, npm ${summary.counts.npm}, distinct texts ${texts.size}, ` +
  `without text ${summary.missingTexts.length}, review ${problems.length}`);
for (const p of problems) console.log(`  ${p.verdict}: ${p.eco} ${p.name}@${p.version} – ${p.license}`);
if (CHECK) process.exit(problems.some((p) => p.verdict === 'INCOMPATIBLE') ? 1 : 0);
mkdirSync(dirname(OUT), { recursive: true });
writeFileSync(OUT, lines.join('\n'), 'utf8');
writeFileSync(OUT_JSON, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
console.log(`written ${OUT} (${Math.round(lines.join('\n').length / 1024)} KiB)`);
