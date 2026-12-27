/**
 * RayCraft updater: version order, error mapping, auto-check switch, unsaved
 * work detection, and the feed script (signature, URL, version, downgrade).
 * Signature fixtures come from `src-tauri/tests/fixtures/updater` (real key +
 * a throwaway key whose private half was deleted after signing).
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import {
  flushSceneAutosave,
  hasUnsavedSceneChanges,
  isAutoCheckEnabled,
  parseUpdaterError,
  releaseTagUrl,
  runPreInstallChecks,
  setAutoCheckEnabled,
  STORAGE_KEY_AUTO_CHECK,
} from '@/features/updater/updateBridge';

const ROOT = process.cwd();
const FX = path.join(ROOT, 'src-tauri', 'tests', 'fixtures', 'updater');
const fx = (n: string) => fs.readFileSync(path.join(FX, n));
const fxs = (n: string) => fs.readFileSync(path.join(FX, n), 'utf8').trim();

type FeedModule = {
  compareSemver: (a: string, b: string) => number;
  verifyMinisign: (data: Buffer, sig: string, pub: string) => { keyId: string };
  validateFeed: (feed: unknown, ctx: Record<string, unknown>) => string[];
  buildFeed: (o: Record<string, unknown>) => { platforms: Record<string, { url: string; signature: string }> } & Record<string, unknown>;
  readConf: () => { version: string; pubkey: string };
  FEED_URL: string;
  DOWNLOAD_PREFIX: string;
  releaseSums: (files: string[]) => string;
  FEED_GITATTRIBUTES: string;
};
const loadFeed = async (): Promise<FeedModule> =>
  (await import(pathToFileURL(path.join(ROOT, 'scripts', 'release', 'updateFeed.mjs')).href)) as FeedModule;

// --- throwaway minisign key made in the test (never stored) ----------------

function throwawayKey() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  const raw = publicKey.export({ format: 'der', type: 'spki' }).subarray(12);
  const keyId = crypto.randomBytes(8);
  const pub = Buffer.from(
    `untrusted comment: minisign public key ${keyId.toString('hex')}\n${Buffer.concat([Buffer.from('Ed'), keyId, raw]).toString('base64')}\n`,
  ).toString('base64');
  const sign = (data: Buffer, fileName: string, idOverride?: Buffer) => {
    const id = idOverride ?? keyId;
    const hash = crypto.createHash('blake2b512').update(data).digest();
    const sig = crypto.sign(null, hash, privateKey);
    const trusted = `timestamp:1766750000\tfile:${fileName}`;
    const globalSig = crypto.sign(null, Buffer.concat([sig, Buffer.from(trusted)]), privateKey);
    const text = `untrusted comment: signature from tauri secret key\n${Buffer.concat([Buffer.from('ED'), id, sig]).toString('base64')}\ntrusted comment: ${trusted}\n${globalSig.toString('base64')}\n`;
    return Buffer.from(text).toString('base64');
  };
  return { pub, sign, keyId };
}

// --- versions --------------------------------------------------------------

test('semver: beta.1 < beta.2 < 0.4.0, beta.9 < beta.10, no downgrade', async () => {
  const { compareSemver } = await loadFeed();
  assert.equal(compareSemver('0.4.0-beta.1', '0.4.0-beta.2'), -1);
  assert.equal(compareSemver('0.4.0-beta.2', '0.4.0'), -1);
  assert.equal(compareSemver('0.4.0-beta.1', '0.4.0'), -1);
  assert.equal(compareSemver('0.4.0', '0.4.0-beta.2'), 1);
  assert.equal(compareSemver('0.4.0-beta.9', '0.4.0-beta.10'), -1);
  assert.equal(compareSemver('v0.4.0', '0.4.0'), 0);
  assert.throws(() => compareSemver('0.4', '0.4.0'));
});

// --- bridge helpers --------------------------------------------------------

test('backend error strings map to kinds; unknown text becomes other', () => {
  const e = parseUpdaterError('feed-unreachable: error sending request');
  assert.equal(e.kind, 'feed-unreachable');
  assert.equal(e.detail, 'error sending request');
  assert.equal(parseUpdaterError(new Error('signature-invalid: bad')).kind, 'signature-invalid');
  assert.equal(parseUpdaterError('feed-invalid: expected value at line 1').kind, 'feed-invalid');
  assert.equal(parseUpdaterError('boom').kind, 'other');
  assert.equal(parseUpdaterError('nonsense-kind: x').kind, 'other');
});

test('automatic check: on by default, can be switched off and on', () => {
  const store = new Map<string, string>();
  const storage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) };
  assert.equal(isAutoCheckEnabled(storage), true);
  setAutoCheckEnabled(false, storage);
  assert.equal(store.get(STORAGE_KEY_AUTO_CHECK), '0');
  assert.equal(isAutoCheckEnabled(storage), false);
  setAutoCheckEnabled(true, storage);
  assert.equal(isAutoCheckEnabled(storage), true);
});

test('unsaved scene is detected; a missing or broken hook counts as unsaved', () => {
  assert.equal(hasUnsavedSceneChanges({ __df_hasUnsavedSceneChanges: () => true }), true);
  assert.equal(hasUnsavedSceneChanges({ __df_hasUnsavedSceneChanges: () => false }), false);
  // R9-5 (A7): unknown state is not "saved".
  assert.equal(hasUnsavedSceneChanges({}), true);
  assert.equal(hasUnsavedSceneChanges(undefined), true);
  assert.equal(hasUnsavedSceneChanges({ __df_hasUnsavedSceneChanges: () => undefined as unknown as boolean }), true);
  assert.equal(hasUnsavedSceneChanges({ __df_hasUnsavedSceneChanges: () => { throw new Error('x'); } }), true);
});

test('autosave before the installer reports failure instead of swallowing it', async () => {
  assert.equal(await flushSceneAutosave({ __df_flushAutosave: async () => true }), true);
  assert.equal(await flushSceneAutosave({ __df_flushAutosave: async () => false }), false);
  assert.equal(await flushSceneAutosave({ __df_flushAutosave: async () => {} }), false);
  assert.equal(await flushSceneAutosave({ __df_flushAutosave: async () => { throw new Error('disk full'); } }), false);
  assert.equal(await flushSceneAutosave({}), false);
});

test('pre-install checks: headless probe before the flush, nothing awaited after the last look', async () => {
  const log: string[] = [];
  let dirty = false;
  const deps = (opts: { changeDuringProbe?: boolean; changeDuringFlush?: boolean; flushOk?: boolean }) => ({
    headlessRunning: async () => {
      log.push('probe');
      await new Promise((r) => setTimeout(r, 5));
      if (opts.changeDuringProbe) dirty = true;
      return true;
    },
    hasUnsaved: () => { log.push('look'); return dirty; },
    flush: async () => {
      log.push('flush');
      await new Promise((r) => setTimeout(r, 5));
      if (opts.changeDuringFlush) dirty = true;
      return opts.flushOk ?? true;
    },
  });

  const clean = await runPreInstallChecks(deps({}));
  assert.deepEqual(log, ['probe', 'look', 'flush', 'look'], 'probe first, the final look comes last');
  assert.deepEqual(clean, { headlessRunning: true, flushed: true, unsavedBefore: false, unsavedAfter: false });

  // A change while the (slow) probe runs is seen before the flush, so the autosave has it.
  log.length = 0; dirty = false;
  const duringProbe = await runPreInstallChecks(deps({ changeDuringProbe: true }));
  assert.equal(duringProbe.unsavedBefore, true);

  // A change while the autosave runs is seen by the final look.
  dirty = false;
  const duringFlush = await runPreInstallChecks(deps({ changeDuringFlush: true, flushOk: false }));
  assert.deepEqual([duringFlush.unsavedBefore, duringFlush.unsavedAfter, duringFlush.flushed], [false, true, false]);
});

test('a changed update is its own error class', () => {
  assert.equal(parseUpdaterError('update-changed: the available update changed to 0.4.0-beta.3').kind, 'update-changed');
});

test('release links point to hellraicer/RayCraft', () => {
  assert.equal(releaseTagUrl('0.4.0-beta.2'), 'https://github.com/hellraicer/RayCraft/releases/tag/v0.4.0-beta.2');
});

// --- signatures (real tauri-signer output) ---------------------------------

test('real RayCraft signature verifies against tauri.conf.json pubkey', async () => {
  const { verifyMinisign, readConf } = await loadFeed();
  const { pubkey } = readConf();
  assert.equal(fxs('raycraft.pub'), pubkey);
  const r = verifyMinisign(fx('payload.bin'), fxs('payload.bin.sig.raycraft'), pubkey);
  assert.equal(r.keyId, 'AC02347C8DA1A220');
});

test('tampered file is rejected', async () => {
  const { verifyMinisign, readConf } = await loadFeed();
  const data = Buffer.from(fx('payload.bin'));
  data[5] ^= 0x20;
  assert.throws(() => verifyMinisign(data, fxs('payload.bin.sig.raycraft'), readConf().pubkey), /does not match the file/);
});

test('signature by a foreign key is rejected', async () => {
  const { verifyMinisign, readConf } = await loadFeed();
  const { pubkey } = readConf();
  // throwaway key from tauri signer (private half deleted)
  verifyMinisign(fx('payload.bin'), fxs('payload.bin.sig.throwaway'), fxs('throwaway.pub'));
  assert.throws(() => verifyMinisign(fx('payload.bin'), fxs('payload.bin.sig.throwaway'), pubkey), /foreign key/);
  // foreign key that fakes the RayCraft key id: the crypto check must still fail
  const fake = throwawayKey();
  const rcId = Buffer.from(Buffer.from(Buffer.from(pubkey, 'base64').toString('utf8').split('\n')[1], 'base64').subarray(2, 10));
  const forgedSameId = fake.sign(fx('payload.bin'), 'payload.bin', rcId);
  assert.throws(() => verifyMinisign(fx('payload.bin'), forgedSameId, pubkey), /does not match the file/);
});

// --- feed building and checks ----------------------------------------------

test('feed: correct feed passes; http, foreign url, downgrade, wrong name, broken json fail', async () => {
  const { buildFeed, validateFeed, DOWNLOAD_PREFIX, FEED_URL } = await loadFeed();
  assert.ok(FEED_URL.startsWith('https://') && !FEED_URL.includes('releases/latest'));
  const key = throwawayKey();
  const version = '0.4.0-beta.2';
  const name = `RayCraft_${version}_x64-setup.exe`;
  const bytes = crypto.randomBytes(4096);
  const signature = key.sign(bytes, name);
  const ctx = { installerBytes: bytes, installerName: name, version, pubkey: key.pub, previousVersion: '0.4.0-beta.1' };

  const feed = buildFeed({ version, installerName: name, signature, pubDate: '2026-12-26T12:00:00Z' });
  assert.deepEqual(validateFeed(feed, ctx), []);
  assert.equal(feed.platforms['windows-x86_64'].url, `${DOWNLOAD_PREFIX}v${version}/${name}`);

  const http = structuredClone(feed);
  http.platforms['windows-x86_64'].url = http.platforms['windows-x86_64'].url.replace('https:', 'http:');
  assert.match(validateFeed(http, ctx).join('\n'), /not https/);

  const foreign = structuredClone(feed);
  foreign.platforms['windows-x86_64-nsis'].url = `https://example.com/v${version}/${name}`;
  assert.match(validateFeed(foreign, ctx).join('\n'), /outside/);

  assert.match(validateFeed(feed, { ...ctx, previousVersion: '0.4.0' }).join('\n'), /no upgrade/);
  assert.match(validateFeed(feed, { ...ctx, previousVersion: version }).join('\n'), /no upgrade/);
  assert.match(validateFeed(feed, { ...ctx, version: '0.4.0-beta.1' }).join('\n'), /app version/);
  assert.match(validateFeed(feed, { ...ctx, installerName: 'RayCraft_0.4.0-beta.3_x64-setup.exe' }).join('\n'), /installer name/);

  const tampered = Buffer.from(bytes);
  tampered[100] ^= 1;
  assert.match(validateFeed(feed, { ...ctx, installerBytes: tampered }).join('\n'), /does not match the file/);
  const other = throwawayKey();
  assert.match(validateFeed(feed, { ...ctx, pubkey: other.pub }).join('\n'), /foreign key/);

  const renamed = buildFeed({ version, installerName: name, signature: key.sign(bytes, 'other.exe') });
  assert.match(validateFeed(renamed, ctx).join('\n'), /signature was made for other\.exe/);

  for (const bad of ['', '   ', null, undefined, 123, 'gestern', '2026-12-27', '2026-12-27 12:00:00', '2026-13-40T99:00:00Z']) {
    const f = structuredClone(feed) as Record<string, unknown>;
    if (bad === undefined) delete f.pub_date;
    else f.pub_date = bad;
    assert.match(validateFeed(f as typeof feed, ctx).join('\n'), /pub_date/, `pub_date ${JSON.stringify(bad)}`);
  }
  for (const good of ['2026-12-27T12:00:00Z', '2026-12-27T12:00:00.123+01:00', '2099-01-01T00:00:00Z']) {
    assert.deepEqual(validateFeed({ ...feed, pub_date: good }, ctx), [], good);
  }

  assert.match(validateFeed({ version: 'latest', platforms: {} }, ctx).join('\n'), /semver/);
  assert.match(validateFeed({ version, platforms: {} }, ctx).join('\n'), /no Windows entry/);
  assert.throws(() => JSON.parse('<html>404</html>'));
});

test('SHA256SUMS lists installer and .sig only, LF; feed branch keeps latest.json byte for byte', async () => {
  const { releaseSums, FEED_GITATTRIBUTES } = await loadFeed();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rc-sums-'));
  try {
    const exe = path.join(dir, 'RayCraft_0.4.0-beta.2_x64-setup.exe');
    fs.writeFileSync(exe, 'abc');
    fs.writeFileSync(exe + '.sig', 'sig');
    const sums = releaseSums([exe, exe + '.sig']);
    assert.equal(sums.includes('\r'), false);
    assert.equal(sums.includes('latest.json'), false);
    assert.match(sums, /^ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  RayCraft_0\.4\.0-beta\.2_x64-setup\.exe\n/);
    assert.equal(sums.trim().split('\n').length, 2);
    assert.equal(FEED_GITATTRIBUTES, 'latest.json -text\n');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});