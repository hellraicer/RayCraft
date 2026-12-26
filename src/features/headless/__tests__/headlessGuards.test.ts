import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough } from 'node:stream';
import test from 'node:test';

import { isAllowedHost, isAllowedOrigin, isApiEnabled, isValidBearer, loadOrCreateToken } from '../../../../scripts/headless/httpGuard';
import { createPathPolicy, resolveReadPath, resolveWriteFolder, resolveWritePath } from '../../../../scripts/headless/pathGuard';
import { ArgumentError, S, validateArguments } from '../../../../scripts/headless/schema';
import { decodeGooLayer, encodeGreyPng, parseGoo } from '../../../../scripts/headless/gooReader';
import { punchesFromArgs } from '../../../../scripts/headless/tools';
import { startMcpServer } from '../../../../scripts/headless/mcpServer';
import type { HeadlessCore } from '../../../../scripts/headless/tools';

function sandbox(): { root: string; outside: string; cleanup: () => void } {
  const base = mkdtempSync(join(tmpdir(), 'r8-headless-test-'));
  const root = join(base, 'erlaubt');
  const outside = join(base, 'draussen');
  mkdirSync(root);
  mkdirSync(outside);
  writeFileSync(join(root, 'modell.stl'), 'x');
  writeFileSync(join(outside, 'geheim.txt'), 'x');
  return { root, outside, cleanup: () => rmSync(base, { recursive: true, force: true }) };
}

/** A test environment; the project's ProcessEnv type insists on NODE_ENV. */
const env = (vars: Record<string, string>): NodeJS.ProcessEnv => vars as NodeJS.ProcessEnv;

test('paths: inside the allowed folder pass, .. and outside are refused', () => {
  const { root, outside, cleanup } = sandbox();
  try {
    const policy = createPathPolicy([root]);
    assert.ok(resolveReadPath(policy, join(root, 'modell.stl')).endsWith('modell.stl'));
    assert.ok(resolveReadPath(policy, 'modell.stl').endsWith('modell.stl'), 'relative to the first folder');
    assert.ok(resolveWritePath(policy, join(root, 'neu.goo')).endsWith('neu.goo'));
    assert.ok(resolveWriteFolder(policy, root));
    assert.throws(() => resolveReadPath(policy, join(outside, 'geheim.txt')), /außerhalb/);
    assert.throws(() => resolveReadPath(policy, `${root}/../draussen/geheim.txt`), /'\.\.'/);
    assert.throws(() => resolveWritePath(policy, join(outside, 'x.goo')), /außerhalb/);
    assert.throws(() => resolveWritePath(policy, join(root, 'fehlt', 'x.goo')), /existiert nicht/);
    assert.throws(() => resolveReadPath(policy, ''), /fehlt/);
    if (process.platform === 'win32') {
      assert.throws(() => resolveReadPath(policy, '\\\\server\\share\\x.stl'), /UNC/);
      assert.throws(() => resolveReadPath(policy, `${join(root, 'modell.stl')}:strom`), /Doppelpunkt/);
    }
  } finally {
    cleanup();
  }
});

test('paths: a link inside the folder that points outside is refused', (t) => {
  const { root, outside, cleanup } = sandbox();
  try {
    try {
      symlinkSync(outside, join(root, 'verweis'), 'junction');
    } catch {
      t.skip('no permission to create a junction here');
      return;
    }
    const policy = createPathPolicy([root]);
    assert.throws(() => resolveReadPath(policy, join(root, 'verweis', 'geheim.txt')), /außerhalb/);
    assert.throws(() => resolveWritePath(policy, join(root, 'verweis', 'neu.goo')), /außerhalb/);
    assert.throws(() => resolveWriteFolder(policy, join(root, 'verweis')), /außerhalb/);
  } finally {
    cleanup();
  }
});

test('http gate: host, origin, bearer token, off by default', () => {
  assert.equal(isAllowedHost('127.0.0.1:47615', 47615), true);
  assert.equal(isAllowedHost('localhost:47615', 47615), true);
  assert.equal(isAllowedHost('evil.example:47615', 47615), false);
  assert.equal(isAllowedHost('127.0.0.1:1', 47615), false);
  assert.equal(isAllowedHost(undefined, 47615), false);
  assert.equal(isAllowedOrigin(undefined, 47615), true);
  assert.equal(isAllowedOrigin('http://127.0.0.1:47615', 47615), true);
  assert.equal(isAllowedOrigin('https://evil.example', 47615), false);
  assert.equal(isAllowedOrigin('null', 47615), false);
  const token = 'a'.repeat(64);
  assert.equal(isValidBearer(`Bearer ${token}`, token), true);
  assert.equal(isValidBearer(`Bearer ${'b'.repeat(64)}`, token), false);
  assert.equal(isValidBearer(undefined, token), false);
  assert.equal(isValidBearer(token, token), false);
  assert.equal(isApiEnabled(env({})), false);
  assert.equal(isApiEnabled(env({ RAYCRAFT_HEADLESS_API: '1' })), true);
  assert.throws(() => loadOrCreateToken(env({ RAYCRAFT_API_TOKEN: 'kurz' }), 'x'), /zu kurz/);
});

test('token file is created once and reused', () => {
  const dir = mkdtempSync(join(tmpdir(), 'r8-token-'));
  try {
    const file = join(dir, 'token');
    const first = loadOrCreateToken(env({}), file);
    assert.match(first.token, /^[0-9a-f]{64}$/);
    assert.equal(loadOrCreateToken(env({}), file).token, first.token);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('schema: unknown and wrong arguments are refused', () => {
  const schema = S.obj({ a: S.num('a', { minimum: 0 }), b: S.str('b', { enum: ['x', 'y'] }), v: S.vec3('v') }, ['a']);
  validateArguments(schema, { a: 1, b: 'x', v: [1, 2, 3] });
  assert.throws(() => validateArguments(schema, { a: 1, c: 2 }), (e: unknown) => e instanceof ArgumentError && /unbekanntes Feld 'c'/.test(e.message));
  assert.throws(() => validateArguments(schema, {}), /Pflichtfeld 'a'/);
  assert.throws(() => validateArguments(schema, { a: -1 }), /mindestens 0/);
  assert.throws(() => validateArguments(schema, { a: 1, b: 'z' }), /erlaubt sind/);
  assert.throws(() => validateArguments(schema, { a: 1, v: [1, 2] }), /mindestens 3/);
});

test('punch centres in mm become the app\'s normalised centres', () => {
  const soup = new Float32Array([0, 0, 0, 10, 0, 0, 0, 20, 40]);
  const [punch] = punchesFromArgs(soup, [{ mitte_mm: [5, 10, 10], radius_mm: 1, richtung: [0, 0, 1], tiefe_mm: 3 }]);
  assert.deepEqual(punch, { centerNorm: [0.5, 0.5, 0.25], radiusMm: 1, direction: [0, 0, 1], lengthMm: 3 });
  assert.throws(() => punchesFromArgs(soup, [{ radius_mm: 1 }]), /genau eines/);
});

/** A minimal GOO: header with LayerCount 1, 4×2 pixels, one layer. */
function tinyGoo(): Buffer {
  const pre = Buffer.alloc(194);
  pre.write('V3.0', 0, 'latin1');
  const previews = Buffer.alloc(26912 + 2 + 168200 + 2);
  const post = Buffer.alloc(167);
  let p = 0;
  post.writeUInt32BE(1, p); p += 4; // LayerCount
  post.writeUInt16BE(4, p); p += 2; // ResolutionX
  post.writeUInt16BE(2, p); p += 2; // ResolutionY
  p += 2; // mirror
  post.writeFloatBE(4, p); p += 4; // DisplayWidth
  post.writeFloatBE(2, p); // DisplayHeight
  const headerLen = pre.length + previews.length + post.length;
  // LayerDefAddress sits at a fixed offset inside `post`: after the fields up to PriceCurrencySymbol.
  const layerDefOffsetInPost = 4 + 2 + 2 + 1 + 1 + 4 * 4 + 4 + 1 + 4 + 4 * 6 + 4 + 4 + 4 * 16 + 2 + 2 + 1 + 4 + 4 * 3 + 8;
  post.writeUInt32BE(headerLen, layerDefOffsetInPost);
  // RLE: 3 white pixels (0b11, run 3), 5 black (0b00, run 5), checksum.
  const body = Buffer.from([0xc3, 0x05]);
  const sum = body.reduce((a, b) => (a + b) & 0xff, 0);
  const rle = Buffer.concat([Buffer.from([0x55]), body, Buffer.from([(~sum) & 0xff])]);
  const def = Buffer.alloc(70);
  def.writeUInt32BE(rle.length, 66);
  return Buffer.concat([pre, previews, post, def, rle, Buffer.from([0x0d, 0x0a])]);
}

test('goo reader decodes header and RLE', () => {
  const buf = tinyGoo();
  const goo = parseGoo(buf);
  assert.equal(goo.layers.length, 1);
  assert.equal(goo.header.ResolutionX, 4);
  const pixels = decodeGooLayer(buf, goo, 0);
  assert.deepEqual([...pixels], [255, 255, 255, 0, 0, 0, 0, 0]);
  const png = encodeGreyPng(4, 2, pixels);
  assert.equal(png.subarray(1, 4).toString('latin1'), 'PNG');
  const broken = Buffer.from(buf);
  broken[broken.length - 3] ^= 0xff;
  assert.throws(() => decodeGooLayer(broken, parseGoo(broken), 0), /Prüfsumme/);
});

test('mcp stdio: initialize, tools/list, unknown tool, ping', async () => {
  const fakeCore = {
    listTools: () => [{ name: 'x', title: 'X', description: 'd', inputSchema: S.obj({}) }],
    call: async () => ({ ok: true, data: { fertig: true } }),
    jobs: { stopAll: () => undefined },
  } as unknown as HeadlessCore;
  const input = new PassThrough();
  const output = new PassThrough();
  const lines: Array<Record<string, unknown>> = [];
  output.on('data', (chunk: Buffer) => {
    for (const line of chunk.toString('utf8').split('\n').filter(Boolean)) lines.push(JSON.parse(line));
  });
  startMcpServer(fakeCore, input, output);
  const send = (m: unknown) => input.write(`${JSON.stringify(m)}\n`);
  send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-03-26' } });
  send({ jsonrpc: '2.0', method: 'notifications/initialized' });
  send({ jsonrpc: '2.0', id: 2, method: 'tools/list' });
  send({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'x', arguments: {} } });
  send({ jsonrpc: '2.0', id: 4, method: 'gibtsnicht' });
  send({ jsonrpc: '2.0', id: 5, method: 'ping' });
  input.write('kein json\n');
  await new Promise((r) => setTimeout(r, 50));
  const byId = (id: number) => lines.find((l) => l.id === id) as { result?: Record<string, unknown>; error?: { code: number } };
  assert.equal((byId(1).result as { protocolVersion: string }).protocolVersion, '2025-03-26');
  assert.equal(((byId(2).result as { tools: unknown[] }).tools).length, 1);
  assert.deepEqual((byId(3).result as { structuredContent: unknown }).structuredContent, { fertig: true });
  assert.equal(byId(4).error?.code, -32601);
  assert.deepEqual(byId(5).result, {});
  assert.ok(lines.some((l) => (l.error as { code?: number } | undefined)?.code === -32700));
  input.end();
});
