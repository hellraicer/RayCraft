#!/usr/bin/env node
/**
 * Builds the headless part of the Windows installer into one folder (default
 * `src-tauri/windows-resources/headless/`, mapped to `<install>\headless\` by
 * `tauri.windows.conf.json`):
 *
 *   raycraft-headless.mjs        MCP server, HTTP API and TypeScript CLI in ONE file (esbuild)
 *   bin\dragonfruit-cli.exe      rust/dragonfruit-cli           (release)
 *   bin\dragonfruit-mesh-repair.exe  rust/dragonfruit-mesh-repair (release, --features manifold)
 *   bin\raycraft-hive.exe        rust/dragonfruit-hive-infill  (release, AGPL-3.0)
 *   node\node.exe                unmodified Node.js runtime + node\LICENSE.txt + node\SOURCE.txt
 *   printers\<plugin>\printers\*.json  the printer presets of plugins/
 *   BUNDLED_PACKAGES.txt         npm packages inside the bundle (each must be listed in
 *                                public/licenses/THIRD_PARTY_LICENSES.txt, checked here)
 *   RayCraft-API.cmd             starts the HTTP API by hand (RAYCRAFT_HEADLESS_API=1)
 *   README.txt                   tracked in the repo, kept
 *   MANIFEST.txt                 SHA-256 of every file
 *
 * Options:
 *   --out <dir>            target folder (emptied first; must be a folder named "headless")
 *   --node <node.exe>      runtime to ship (default RAYCRAFT_BUNDLE_NODE, else this node)
 *   --cargo-target <dir>   CARGO_TARGET_DIR for the three Rust programs (or RAYCRAFT_HEADLESS_CARGO_TARGET;
 *                          default: each crate's own target folder)
 *   --skip-rust            take the programs from the target folder as they are (no cargo run)
 *
 * Cargo runs with --locked --offline: nothing is downloaded.
 */
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const out = resolve(opt('--out') ?? join(repo, 'src-tauri', 'windows-resources', 'headless'));
const nodeSrc = resolve(opt('--node') ?? process.env.RAYCRAFT_BUNDLE_NODE ?? process.execPath);
const cargoTargetArg = opt('--cargo-target') ?? process.env.RAYCRAFT_HEADLESS_CARGO_TARGET;
const cargoTarget = cargoTargetArg ? resolve(cargoTargetArg) : null;
const skipRust = args.includes('--skip-rust');

function fail(message) {
  console.error(`[headless-bundle] ${message}`);
  process.exit(1);
}
const log = (message) => console.error(`[headless-bundle] ${message}`);

if (basename(out).toLowerCase() !== 'headless') fail(`--out muss ein Ordner namens "headless" sein: ${out}`);

// ── Node runtime: version at least the project's engines minimum ─────────────
const pkg = JSON.parse(readFileSync(join(repo, 'package.json'), 'utf8'));
const minNode = /(\d+)\.(\d+)\.(\d+)/.exec(pkg.engines?.node ?? '')?.slice(1).map(Number);
if (!existsSync(nodeSrc)) fail(`Node-Laufzeit nicht gefunden: ${nodeSrc}`);
const nodeVersion = execFileSync(nodeSrc, ['--version'], { encoding: 'utf8' }).trim();
const have = /^v(\d+)\.(\d+)\.(\d+)$/.exec(nodeVersion)?.slice(1).map(Number);
if (!have || !minNode) fail(`Node-Version nicht lesbar: ${nodeVersion}`);
const cmp = have[0] - minNode[0] || have[1] - minNode[1] || have[2] - minNode[2];
if (cmp < 0 || have[0] !== minNode[0]) fail(`Node ${nodeVersion} passt nicht zu engines.node ${pkg.engines.node}`);
// Only the exact official build is shipped: version and SHA-256 from
// https://nodejs.org/dist/v24.22.3/SHASUMS256.txt (line "win-x64/node.exe"), and the full
// LICENSE of the same tag (github.com/nodejs/node/blob/v24.22.3/LICENSE, LF as published).
// A newer Node needs both values updated from the official sources.
const NODE_PINNED_VERSION = 'v24.22.3';
const NODE_PINNED_SHA256 = '86FC4785327DB5F5C7558DC6156C543B433C313E813A222E088086222AB4AFA6';
const NODE_LICENSE_SHA256 = '5888DBB9A1D2B18F2C3E6C5F6AF1B39DE658372B402A0577B002777F14C62ACE';
const sha = (file) => createHash('sha256').update(readFileSync(file)).digest('hex').toUpperCase();
if (process.platform === 'win32') {
  if (nodeVersion !== NODE_PINNED_VERSION) fail(`Node ${nodeVersion} ist nicht die festgeschriebene ${NODE_PINNED_VERSION}`);
  if (sha(nodeSrc) !== NODE_PINNED_SHA256) fail(`node.exe weicht von der offiziellen SHASUMS256 ab (${sha(nodeSrc)})`);
}
const nodeLicense = join(repo, 'scripts', 'headless', 'node-LICENSE.txt');
if (sha(nodeLicense) !== NODE_LICENSE_SHA256) fail(`node-LICENSE.txt ist nicht die vollständige LICENSE von ${NODE_PINNED_VERSION}`);

// ── Rust programs ────────────────────────────────────────────────────────────
const exe = process.platform === 'win32' ? '.exe' : '';
const rust = [
  { crate: 'dragonfruit-cli', bin: `dragonfruit-cli${exe}`, features: [] },
  { crate: 'dragonfruit-mesh-repair', bin: `dragonfruit-mesh-repair${exe}`, features: ['--features', 'manifold'] },
  { crate: 'dragonfruit-hive-infill', bin: `raycraft-hive${exe}`, features: [] },
];
// Panic messages carry source paths; the shipped programs name them relative to neutral
// prefixes instead of the build machine's folders (repo, cargo registry).
const cargoEnv = { ...process.env, ...(cargoTarget ? { CARGO_TARGET_DIR: cargoTarget } : {}) };
if (!process.env.RUSTFLAGS && !process.env.CARGO_ENCODED_RUSTFLAGS) {
  const cargoHome = process.env.CARGO_HOME ? resolve(process.env.CARGO_HOME) : join(process.env.USERPROFILE ?? process.env.HOME ?? '', '.cargo');
  cargoEnv.CARGO_ENCODED_RUSTFLAGS = [`--remap-path-prefix=${repo}=raycraft`, `--remap-path-prefix=${cargoHome}=cargo`].join('\x1f');
} else {
  log('RUSTFLAGS gesetzt: Pfade werden nicht umbenannt (--remap-path-prefix).');
}
for (const r of rust) {
  const crateDir = join(repo, 'rust', r.crate);
  r.built = join(cargoTarget ?? join(crateDir, 'target'), 'release', r.bin);
  if (skipRust) continue;
  log(`cargo build --release ${r.crate}`);
  execFileSync('cargo', ['build', '--release', '--locked', '--offline', ...r.features], {
    cwd: crateDir,
    stdio: ['ignore', 'inherit', 'inherit'],
    env: cargoEnv,
  });
}
for (const r of rust) if (!existsSync(r.built)) fail(`Programm fehlt: ${r.built}`);
for (const r of rust) {
  if (readFileSync(r.built).includes(Buffer.from(repo, 'latin1'))) {
    const text = `${r.bin} enthält den Baupfad ${repo} (ohne --remap-path-prefix gebaut?)`;
    if (skipRust) log(`Warnung: ${text}`); else fail(text);
  }
}

// ── Bundle ───────────────────────────────────────────────────────────────────
const esbuild = await import('esbuild');
const stub = (name) => join(repo, 'scripts', 'test-unit', name);
const raycraftPlugin = {
  name: 'raycraft-headless',
  setup(build) {
    // The German texts the servers would read from the repo.
    build.onResolve({ filter: /^raycraft-embedded:texts$/ }, () => ({ path: 'texts', namespace: 'raycraft-embedded' }));
    build.onLoad({ filter: /.*/, namespace: 'raycraft-embedded' }, () => ({
      contents: `export const po = ${JSON.stringify(readFileSync(join(repo, 'src', 'locales', 'de.po'), 'utf8'))};\n`
        + `export const failure = ${JSON.stringify(readFileSync(join(repo, 'src', 'features', 'slicing', 'sliceFailure.ts'), 'utf8'))};\n`,
      loader: 'js',
    }));
    // The CLI's loader hook for the Lingui macro stubs: the bundle maps them directly (alias).
    build.onResolve({ filter: /test-unit[\\/]register\.mjs$/ }, () => ({ path: 'register', namespace: 'raycraft-empty' }));
    build.onLoad({ filter: /.*/, namespace: 'raycraft-empty' }, () => ({ contents: '', loader: 'js' }));
    // `scene slice` loads three modules lazily through createRequire; in the bundle they are
    // literal requires, so esbuild includes them.
    build.onLoad({ filter: /dragonfruit-ts-cli\.ts$/ }, (a) => {
      const source = readFileSync(a.path, 'utf8');
      let count = 0;
      const contents = source.replace(/requireSceneSliceModule\('([^']+)'\)/g, (_m, p) => {
        count += 1;
        return `requireSceneSliceModule('${p}', () => require('${p}'))`;
      });
      if (count < 3) throw new Error(`dragonfruit-ts-cli.ts: erwartet 3 Lazy-Module, gefunden ${count}`);
      return { contents, loader: 'ts' };
    });
  },
};

// Everything but the tracked README.txt is rebuilt.
mkdirSync(out, { recursive: true });
for (const name of readdirSync(out)) if (name !== 'README.txt') rmSync(join(out, name), { recursive: true, force: true });
const bundleFile = join(out, 'raycraft-headless.mjs');
log('esbuild');
const result = await esbuild.build({
  absWorkingDir: repo,
  entryPoints: [join(repo, 'scripts', 'headless', 'bundleEntry.ts')],
  outfile: bundleFile,
  bundle: true,
  platform: 'node',
  format: 'esm',
  target: `node${minNode[0]}`,
  minify: true,
  legalComments: 'eof',
  metafile: true,
  logLevel: 'warning',
  tsconfig: join(repo, 'tsconfig.json'),
  define: { __RAYCRAFT_HEADLESS_BUNDLE__: 'true', 'process.env.NODE_ENV': '"production"' },
  alias: { '@lingui/core/macro': stub('linguiCoreMacroStub.mjs'), '@lingui/react/macro': stub('linguiReactMacroStub.mjs') },
  // CommonJS packages inside an ES module bundle still call require() for Node's own modules.
  banner: { js: "import { createRequire as __rcCreateRequire } from 'node:module'; const require = __rcCreateRequire(import.meta.url);" },
  plugins: [raycraftPlugin],
});

// ── Packages in the bundle vs. the licence list ──────────────────────────────
const packages = new Map();
for (const input of Object.keys(result.metafile.inputs)) {
  const path = input.replace(/\\/g, '/');
  const at = path.lastIndexOf('node_modules/');
  if (at < 0) continue;
  const m = /^((?:@[^/]+\/)?[^/]+)/.exec(path.slice(at + 'node_modules/'.length));
  if (!m) continue;
  const name = m[1];
  const pj = join(repo, path.slice(0, at), 'node_modules', name, 'package.json');
  const version = existsSync(pj) ? JSON.parse(readFileSync(pj, 'utf8')).version : '?';
  packages.set(`${name} ${version}`, { name, version });
}
const licences = readFileSync(join(repo, 'public', 'licenses', 'THIRD_PARTY_LICENSES.txt'), 'utf8');
const missing = [...packages.values()].filter((p) => !licences.includes(`\n${p.name} ${p.version} – `));
if (missing.length > 0) fail(`Pakete im Bündel ohne Eintrag in THIRD_PARTY_LICENSES.txt: ${missing.map((p) => `${p.name}@${p.version}`).join(', ')}`);
writeFileSync(join(out, 'BUNDLED_PACKAGES.txt'), [
  'npm packages inside raycraft-headless.mjs (licences: licenses\\THIRD_PARTY_LICENSES.txt;',
  'their licence comments are kept at the end of the bundle). RayCraft code: AGPL-3.0.',
  '',
  ...[...packages.keys()].sort(),
  '',
].join('\r\n'));

// ── Programs, runtime, presets ───────────────────────────────────────────────
mkdirSync(join(out, 'bin'));
for (const r of rust) copyFileSync(r.built, join(out, 'bin', r.bin));
mkdirSync(join(out, 'node'));
copyFileSync(nodeSrc, join(out, 'node', `node${exe}`));
copyFileSync(nodeLicense, join(out, 'node', 'LICENSE.txt'));
writeFileSync(join(out, 'node', 'SOURCE.txt'), [
  `Node.js ${nodeVersion} (win-x64), unmodified official build`,
  `SHA-256 ${sha(nodeSrc)} (= https://nodejs.org/dist/${nodeVersion}/SHASUMS256.txt, win-x64/node.exe)`,
  'Licence: LICENSE.txt in this folder, the complete LICENSE of this tag including the',
  `built-in libraries: https://github.com/nodejs/node/blob/${nodeVersion}/LICENSE`,
  '',
].join('\r\n'));
for (const plugin of readdirSync(join(repo, 'plugins'))) {
  const dir = join(repo, 'plugins', plugin, 'printers');
  if (!existsSync(dir) || !statSync(dir).isDirectory()) continue;
  const target = join(out, 'printers', plugin, 'printers');
  for (const file of readdirSync(dir).filter((f) => f.endsWith('.json'))) {
    mkdirSync(target, { recursive: true });
    copyFileSync(join(dir, file), join(target, file));
  }
}

// Starter for the HTTP API: only by hand, never at login. %~dp0 is this folder, spaces and
// umlauts included. The window stays open after the end so a refusal can be read.
writeFileSync(join(out, 'RayCraft-API.cmd'), [
  '@echo off',
  'rem RayCraft HTTP-API / HTTP API: nur 127.0.0.1, mit Token. Ende: Strg+C oder Fenster schliessen.',
  'setlocal',
  'set "RAYCRAFT_HEADLESS_API=1"',
  '"%~dp0node\\node.exe" "%~dp0raycraft-headless.mjs" api',
  'if not "%RAYCRAFT_API_NOPAUSE%"=="1" pause',
  '',
].join('\r\n'));

// ── Manifest ─────────────────────────────────────────────────────────────────
const files = [];
const walk = (dir) => {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p);
    else files.push(p);
  }
};
walk(out);
// The installer deletes on update/uninstall exactly the paths listed here
// (src-tauri/nsis/headless-hooks.nsh reads them as plain ASCII, "<sha>  <size>  <path>").
const manifest = files.sort().map((f) => {
  const rel = relative(out, f);
  if (!/^[\x21-\x7e]+(?: [\x21-\x7e]+)*$/.test(rel) || rel.includes('  ') || /[:*?"<>|/]|\.\./.test(rel)) {
    fail(`Pfad im Headless-Ordner ist für das Manifest ungeeignet (nur ASCII, keine Sonderzeichen): ${rel}`);
  }
  return `${sha(f)}  ${statSync(f).size}  ${rel}`;
});
writeFileSync(join(out, 'MANIFEST.txt'), `${manifest.join('\r\n')}\r\n`);
log(`fertig: ${files.length + 1} Dateien in ${out}; Bündel ${statSync(bundleFile).size} Bytes; ${packages.size} npm-Pakete; Node ${nodeVersion}`);
