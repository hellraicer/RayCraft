#!/usr/bin/env node
/**
 * RayCraft update feed: build `latest.json` from an installer + its `.sig`
 * and cross-check version, URL and signature. Publishes nothing.
 *
 * Build:
 *   node scripts/release/updateFeed.mjs build \
 *     --installer src-tauri/target/.../RayCraft_0.4.0-beta.6_x64-setup.exe \
 *     --sig       src-tauri/target/.../RayCraft_0.4.0-beta.6_x64-setup.exe.sig \
 *     [--notes-file notes.md] [--pub-date 2026-12-26T12:00:00Z] \
 *     [--previous-feed old-latest.json] [--out latest.json]
 *
 * Check an existing feed against the installer:
 *   node scripts/release/updateFeed.mjs check --feed latest.json --installer <exe>
 *
 * Checks: version = tauri.conf.json version = version in the file name; semver
 * valid; no downgrade against --previous-feed; URL https and inside
 * github.com/hellraicer/RayCraft/releases/download/v<version>/; signature
 * verifies against the pubkey in tauri.conf.json (minisign, Ed25519, prehashed
 * BLAKE2b-512 as written by `tauri signer`), trusted comment names the file.
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const REPO = 'hellraicer/RayCraft';
export const DOWNLOAD_PREFIX = `https://github.com/${REPO}/releases/download/`;
export const FEED_URL = `https://raw.githubusercontent.com/${REPO}/update-feed/latest.json`;
export const PLATFORM_KEYS = ['windows-x86_64-nsis', 'windows-x86_64'];

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const DEFAULT_CONF = path.join(ROOT, 'src-tauri', 'tauri.conf.json');

// ---------------------------------------------------------------------------
// Semver (2.0 precedence incl. prerelease identifiers)
// ---------------------------------------------------------------------------

const SEMVER_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;

export function parseSemver(v) {
  const m = SEMVER_RE.exec(String(v).replace(/^v/, ''));
  if (!m) throw new Error(`not a semver version: ${v}`);
  return { major: +m[1], minor: +m[2], patch: +m[3], pre: m[4] ? m[4].split('.') : [] };
}

export function compareSemver(a, b) {
  const x = parseSemver(a);
  const y = parseSemver(b);
  for (const k of ['major', 'minor', 'patch']) {
    if (x[k] !== y[k]) return x[k] < y[k] ? -1 : 1;
  }
  if (!x.pre.length || !y.pre.length) {
    return x.pre.length === y.pre.length ? 0 : x.pre.length ? -1 : 1;
  }
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i++) {
    const p = x.pre[i];
    const q = y.pre[i];
    if (p === undefined) return -1;
    if (q === undefined) return 1;
    if (p === q) continue;
    const pn = /^\d+$/.test(p);
    const qn = /^\d+$/.test(q);
    if (pn && qn) return +p < +q ? -1 : 1;
    if (pn !== qn) return pn ? -1 : 1;
    return p < q ? -1 : 1;
  }
  return 0;
}

// ---------------------------------------------------------------------------
// minisign (format used by tauri signer / tauri-plugin-updater)
// ---------------------------------------------------------------------------

// minisign prints key ids little-endian (as in the public key comment).
const keyIdHex = (id) => Buffer.from(id).reverse().toString('hex').toUpperCase();
const b64 = (s) => Buffer.from(String(s).trim(), 'base64');
const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

export function decodePublicKey(pubkeyB64) {
  const text = b64(pubkeyB64).toString('utf8');
  const lines = text.split(/\r?\n/).filter(Boolean);
  if (lines.length < 2 || !lines[0].startsWith('untrusted comment:')) throw new Error('pubkey: not a minisign public key');
  const raw = b64(lines[1]);
  if (raw.length !== 42 || raw.subarray(0, 2).toString('latin1') !== 'Ed') throw new Error('pubkey: unexpected format');
  return { keyId: raw.subarray(2, 10), key: raw.subarray(10, 42) };
}

export function decodeSignature(sigB64) {
  const text = b64(sigB64).toString('utf8');
  const lines = text.split(/\r?\n/);
  if (lines.length < 4 || !lines[0].startsWith('untrusted comment:') || !lines[2].startsWith('trusted comment: ')) {
    throw new Error('signature: not a minisign signature');
  }
  const raw = b64(lines[1]);
  const alg = raw.subarray(0, 2).toString('latin1');
  if (raw.length !== 74 || (alg !== 'ED' && alg !== 'Ed')) throw new Error('signature: unexpected format');
  const globalSig = b64(lines[3]);
  if (globalSig.length !== 64) throw new Error('signature: bad global signature');
  return {
    alg,
    keyId: raw.subarray(2, 10),
    sig: raw.subarray(10, 74),
    trustedComment: lines[2].slice('trusted comment: '.length),
    globalSig,
  };
}

function edVerify(key32, message, sig) {
  const keyObj = crypto.createPublicKey({ key: Buffer.concat([ED25519_SPKI_PREFIX, key32]), format: 'der', type: 'spki' });
  return crypto.verify(null, message, keyObj, sig);
}

/** Throws with a reason when `data` is not signed by `pubkeyB64`. */
export function verifyMinisign(data, sigB64, pubkeyB64) {
  const pk = decodePublicKey(pubkeyB64);
  const s = decodeSignature(sigB64);
  if (!pk.keyId.equals(s.keyId)) {
    throw new Error(`signature: key id ${keyIdHex(s.keyId)} does not match pubkey ${keyIdHex(pk.keyId)} (foreign key)`);
  }
  const message = s.alg === 'ED' ? crypto.createHash('blake2b512').update(data).digest() : data;
  if (!edVerify(pk.key, message, s.sig)) throw new Error('signature: does not match the file (tampered or wrong file)');
  if (!edVerify(pk.key, Buffer.concat([s.sig, Buffer.from(s.trustedComment, 'utf8')]), s.globalSig)) {
    throw new Error('signature: trusted comment was altered');
  }
  return { keyId: keyIdHex(pk.keyId), trustedComment: s.trustedComment };
}

// ---------------------------------------------------------------------------
// Feed
// ---------------------------------------------------------------------------

export function isLoopbackUrl(u) {
  try {
    const url = new URL(u);
    return ['http:', 'https:'].includes(url.protocol) && ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname);
  } catch {
    return false;
  }
}

export function readConf(confPath = DEFAULT_CONF) {
  const conf = JSON.parse(fs.readFileSync(confPath, 'utf8'));
  return { version: conf.version, pubkey: conf.plugins?.updater?.pubkey };
}

export function expectedInstallerName(version) {
  return `RayCraft_${version}_x64-setup.exe`;
}

export function downloadUrl(version, fileName) {
  return `${DOWNLOAD_PREFIX}v${version}/${encodeURIComponent(fileName)}`;
}

/**
 * Validate one feed object against the installer bytes. Returns a list of
 * problems (empty = ok). `allowUrlPrefix` is only for local test feeds.
 */
export function validateFeed(feed, { installerBytes, installerName, version, pubkey, previousVersion, allowUrlPrefix }) {
  const problems = [];
  try {
    parseSemver(feed.version);
  } catch (e) {
    problems.push(e.message);
    return problems;
  }
  if (version && feed.version !== version) problems.push(`feed version ${feed.version} != app version ${version}`);
  if (previousVersion && compareSemver(feed.version, previousVersion) <= 0) {
    problems.push(`no upgrade: ${feed.version} is not newer than ${previousVersion}`);
  }
  if (installerName && installerName !== expectedInstallerName(feed.version)) {
    problems.push(`installer name ${installerName} does not match version (${expectedInstallerName(feed.version)})`);
  }
  const pd = feed.pub_date;
  if (typeof pd !== 'string' || !RFC3339.test(pd) || Number.isNaN(Date.parse(pd))) {
    problems.push(`pub_date is missing or not an RFC 3339 date: ${JSON.stringify(pd)}`);
  }
  const platforms = feed.platforms ?? {};
  const keys = PLATFORM_KEYS.filter((k) => platforms[k]);
  if (!keys.length) problems.push(`no Windows entry (${PLATFORM_KEYS.join(' / ')})`);
  for (const k of keys) {
    const { url, signature } = platforms[k];
    const prefix = `${DOWNLOAD_PREFIX}v${feed.version}/`;
    const okLocal = allowUrlPrefix && String(url).startsWith(allowUrlPrefix);
    if (!okLocal) {
      if (!String(url).startsWith('https://')) problems.push(`${k}: url is not https: ${url}`);
      else if (!String(url).startsWith(prefix)) problems.push(`${k}: url outside ${prefix}: ${url}`);
      if (installerName && !String(url).endsWith(`/${encodeURIComponent(installerName)}`)) {
        problems.push(`${k}: url does not end with the installer name`);
      }
    }
    try {
      const { trustedComment } = verifyMinisign(installerBytes, signature, pubkey);
      const fileField = /(?:^|\s)file:(\S+)/.exec(trustedComment)?.[1];
      if (installerName && fileField && fileField !== installerName) {
        problems.push(`${k}: signature was made for ${fileField}, not ${installerName}`);
      }
    } catch (e) {
      problems.push(`${k}: ${e.message}`);
    }
  }
  return problems;
}

const RFC3339 = /^\d{4}-\d{2}-\d{2}[Tt]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/;

export function buildFeed({ version, notes, pubDate, installerName, signature, testBaseUrl }) {
  const url = testBaseUrl ? new URL(encodeURIComponent(installerName), testBaseUrl).href : downloadUrl(version, installerName);
  const entry = { signature: String(signature).trim(), url };
  return {
    version,
    notes: notes ?? '',
    pub_date: pubDate ?? new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
    platforms: Object.fromEntries(PLATFORM_KEYS.map((k) => [k, { ...entry }])),
  };
}

// ---------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------

function parseArgs(argv) {
  const out = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) out[a.slice(2)] = argv[++i];
    else out._.push(a);
  }
  return out;
}

function fail(msg) {
  console.error(`FEHLER/ERROR: ${msg}`);
  process.exit(1);
}

/**
 * SHA256SUMS of a release: the installer and its .sig only (latest.json lives on the feed
 * branch, not in the release). sha256sum format, LF line ends.
 */
export function releaseSums(files) {
  return files
    .map((file) => `${crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex')}  ${path.basename(file)}`)
    .join('\n') + '\n';
}

/** .gitattributes for the feed branch: latest.json is stored byte for byte (no CRLF). */
export const FEED_GITATTRIBUTES = 'latest.json -text\n';

function main(argv) {
  const args = parseArgs(argv);
  const cmd = args._[0];
  if (cmd === 'sums') {
    if (!args.installer) fail('--installer missing');
    const files = [args.installer, ...(args.sig ? [args.sig] : [])];
    if (files.some((f) => path.basename(f) === 'latest.json')) fail('latest.json gehoert nicht in SHA256SUMS');
    const out = args.out ?? path.join(path.dirname(args.installer), 'SHA256SUMS');
    fs.writeFileSync(out, releaseSums(files));
    console.log(`ok: ${out} (${files.map((f) => path.basename(f)).join(', ')})`);
    return;
  }
  if (cmd !== 'build' && cmd !== 'check') {
    console.log('usage: updateFeed.mjs build --installer <exe> --sig <exe.sig> [--out latest.json] | check --feed <json> --installer <exe> | sums --installer <exe> [--sig <exe.sig>] [--out SHA256SUMS]');
    process.exit(cmd ? 1 : 0);
  }
  const conf = readConf(args.conf ?? DEFAULT_CONF);
  if (!conf.pubkey) fail('no plugins.updater.pubkey in tauri.conf.json');
  if (!args.installer) fail('--installer missing');
  const installerBytes = fs.readFileSync(args.installer);
  const installerName = path.basename(args.installer);
  const previousVersion = args['previous-feed']
    ? JSON.parse(fs.readFileSync(args['previous-feed'], 'utf8')).version
    : undefined;

  // Local test feed only (RAYCRAFT_UPDATER_TEST_FEED in a test build): loopback URLs.
  const testBaseUrl = args['test-base-url'];
  if (testBaseUrl && !isLoopbackUrl(testBaseUrl)) fail('--test-base-url must be http(s)://127.0.0.1 or localhost');

  let feed;
  if (cmd === 'build') {
    if (!args.sig) fail('--sig missing');
    const notesRaw = args['notes-file'] ? fs.readFileSync(args['notes-file'], 'utf8') : args.notes;
    const notes = typeof notesRaw === 'string' ? notesRaw.replace(/\r\n?/g, '\n') : notesRaw;
    feed = buildFeed({
      version: args.version ?? conf.version,
      notes,
      pubDate: args['pub-date'],
      installerName,
      signature: fs.readFileSync(args.sig, 'utf8'),
      testBaseUrl,
    });
  } else {
    if (!args.feed) fail('--feed missing');
    feed = JSON.parse(fs.readFileSync(args.feed, 'utf8'));
  }

  const ctx = { installerBytes, installerName, version: conf.version, pubkey: conf.pubkey, previousVersion, allowUrlPrefix: testBaseUrl };
  const problems = validateFeed(feed, ctx);
  if (problems.length) fail(`\n  - ${problems.join('\n  - ')}`);

  if (cmd === 'build') {
    const out = args.out ?? 'latest.json';
    fs.writeFileSync(out, `${JSON.stringify(feed, null, 2)}\n`);
    // Beside it for the feed branch, so git never turns the file into CRLF.
    const attributes = path.join(path.dirname(path.resolve(out)), '.gitattributes');
    if (!fs.existsSync(attributes)) fs.writeFileSync(attributes, FEED_GITATTRIBUTES);
    // Read back and check again: what is on disk is what gets published.
    if (fs.readFileSync(out, 'latin1').includes('\r')) fail(`${out} enthaelt CR (CRLF)`);
    const again = validateFeed(JSON.parse(fs.readFileSync(out, 'utf8')), ctx);
    if (again.length) fail(`written file failed the re-check:\n  - ${again.join('\n  - ')}`);
    console.log(`ok: ${out} (version ${feed.version}, signature verified, url ${feed.platforms['windows-x86_64'].url})`);
    console.log(`publish later to: ${FEED_URL}`);
  } else {
    if (fs.readFileSync(args.feed, 'latin1').includes('\r')) console.log(`Warnung: ${args.feed} enthaelt CR (CRLF); im Feed-Branch .gitattributes mit 'latest.json -text' anlegen`);
    console.log(`ok: ${args.feed} matches ${installerName} (version ${feed.version}, signature verified)`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main(process.argv.slice(2));
}
