/**
 * Hardening of the headless MCP/HTTP core (review round 2). One test per confirmed finding; the
 * number in each title is the finding's number in the R8-4 protocol.
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import {
  existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { connect, createServer } from 'node:net';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { PassThrough } from 'node:stream';
import test from 'node:test';

import { serializeVoxlDocumentV2 } from '../../scene/voxl/codec-v2';
import { parseGoo } from '../../../../scripts/headless/gooReader';
import { listAccessEntries, loadOrCreateToken } from '../../../../scripts/headless/httpGuard';
import { createApiServer, MAX_BODY_BYTES } from '../../../../scripts/headless/httpServer';
import { JobManager, JobQueueFullError, MAX_WAITING_JOBS } from '../../../../scripts/headless/jobs';
import { MAX_LINE_BYTES, startMcpServer } from '../../../../scripts/headless/mcpServer';
import {
  copyVerifiedInput, createPathPolicy, isInsideAllowedFolder, publishFile, resolveWritePath,
} from '../../../../scripts/headless/pathGuard';
import { S } from '../../../../scripts/headless/schema';
import { HeadlessCore, JobFiles, defaultConfig } from '../../../../scripts/headless/tools';

const IS_WINDOWS = process.platform === 'win32';
const REPO = resolve(process.cwd()); // npm test runs from the repository root

function sandbox() {
  const base = mkdtempSync(join(tmpdir(), 'r8-hardening-'));
  const root = join(base, 'erlaubt');
  const outside = join(base, 'draussen');
  const temp = join(base, 'zwischen');
  for (const d of [root, outside, temp]) mkdirSync(d);
  return { base, root, outside, temp, cleanup: () => rmSync(base, { recursive: true, force: true }) };
}

function junction(target: string, path: string): boolean {
  try {
    symlinkSync(target, path, 'junction');
    return true;
  } catch {
    return false;
  }
}

const env = (vars: Record<string, string>): NodeJS.ProcessEnv => ({ ...process.env, ...vars }) as NodeJS.ProcessEnv;

function coreFor(root: string, temp: string): HeadlessCore {
  return new HeadlessCore(defaultConfig(env({ RAYCRAFT_HEADLESS_TMP: temp }), createPathPolicy([root])));
}

/** A scene with one external model whose stored file name is `fileName`. */
async function sceneWithRef(path: string, fileName: string): Promise<void> {
  const bytes = await serializeVoxlDocumentV2({
    models: [{
      id: 'm1', name: 'm', visible: true, color: '#a3a3a3', polygonCount: 12,
      transform: { position: { x: 0, y: 0, z: 0 }, rotation: { x: 0, y: 0, z: 0 }, scale: { x: 1, y: 1, z: 1 } },
      mesh: { mode: 'external-file', fileName },
    }] as never,
    activeModelId: 'm1',
    selectedModelIds: [],
    supports: { version: 1, meta: { source: 'test', objectCenter: { x: 0, y: 0, z: 0 } }, roots: [], trunks: [], branches: [], leaves: [], braces: [], knots: [] } as never,
  }, new Map());
  writeFileSync(path, bytes);
}

/** Binary STL with one triangle. */
function oneTriangleStl(): Buffer {
  const buf = Buffer.alloc(84 + 50);
  buf.writeUInt32LE(1, 80);
  [0, 0, 0, 10, 0, 0, 0, 10, 0].forEach((f, k) => buf.writeFloatLE(f, 84 + 12 + k * 4));
  return buf;
}

test('1: a staged scene reads only plain file names from its own folder', async () => {
  const box = sandbox();
  try {
    writeFileSync(join(box.root, 'gut.stl'), oneTriangleStl());
    writeFileSync(join(box.outside, 'geheim.stl'), oneTriangleStl());
    const core = coreFor(box.root, box.temp);
    for (const ref of [join(box.outside, 'geheim.stl'), '..\\draussen\\geheim.stl', '../draussen/geheim.stl', '\\\\server\\share\\x.stl', 'C:geheim.stl']) {
      const scene = join(box.root, 'szene.voxl');
      await sceneWithRef(scene, ref);
      const files = new JobFiles(core);
      try {
        await assert.rejects(files.scene(scene, 'szene', { meshes: true, write: false }), /kein einfacher Dateiname/, ref);
      } finally {
        files.cleanup();
      }
    }
    await sceneWithRef(join(box.root, 'szene.voxl'), 'gut.stl');
    const files = new JobFiles(core);
    try {
      const staged = await files.scene(join(box.root, 'szene.voxl'), 'szene', { meshes: true, write: false });
      assert.ok(existsSync(join(staged.dir, 'gut.stl')), 'the referenced mesh is staged beside the scene');
      assert.ok(!staged.dir.toLowerCase().startsWith(box.root.toLowerCase()), 'staging lives outside the allowed folder');
    } finally {
      files.cleanup();
    }
  } finally {
    box.cleanup();
  }
});

test('2: publishing replaces a hard link under the target name instead of writing through it', () => {
  const box = sandbox();
  try {
    const policy = createPathPolicy([box.root]);
    const victim = join(box.outside, 'opfer.bin');
    writeFileSync(victim, 'UNVERAENDERT');
    linkSync(victim, join(box.root, 'layer_0.png'));
    publishFile(policy, join(box.root, 'layer_0.png'), Buffer.from('PNG'));
    assert.equal(readFileSync(victim, 'utf8'), 'UNVERAENDERT');
    assert.equal(readFileSync(join(box.root, 'layer_0.png'), 'utf8'), 'PNG');
    assert.deepEqual(readdirSync(box.root).filter((f) => f.includes('raycraft-tmp')), [], 'no temporary file left');
  } finally {
    box.cleanup();
  }
});

test('3: a link as write target is refused, also when its target is missing', (t) => {
  const box = sandbox();
  try {
    if (!junction(join(box.outside, 'fehlt'), join(box.root, 'verwaist.stl'))) {
      t.skip('no junctions here');
      return;
    }
    const policy = createPathPolicy([box.root]);
    assert.throws(() => resolveWritePath(policy, join(box.root, 'verwaist.stl')), /Verknüpfung/);
    assert.throws(() => publishFile(policy, join(box.root, 'verwaist.stl'), Buffer.from('x')), /Verknüpfung/);
  } finally {
    box.cleanup();
  }
});

test('4: a folder swapped for a junction while inputs are copied never yields the outside file', async (t) => {
  const box = sandbox();
  const d = join(box.root, 'd');
  const saved = join(box.root, 'd_echt');
  mkdirSync(d);
  writeFileSync(join(d, 'x.stl'), 'INNEN');
  writeFileSync(join(box.outside, 'x.stl'), 'AUSSEN');
  if (!junction(box.outside, join(box.root, 'probe'))) {
    t.skip('no junctions here');
    box.cleanup();
    return;
  }
  rmSync(join(box.root, 'probe'));
  const flipper = spawn(process.execPath, ['-e', `
    const fs=require('fs');const d=${JSON.stringify(d)},s=${JSON.stringify(saved)},o=${JSON.stringify(box.outside)};
    const end=Date.now()+3500;
    while(Date.now()<end){try{fs.renameSync(d,s);fs.symlinkSync(o,d,'junction');fs.unlinkSync(d);fs.renameSync(s,d);}catch(e){}}
    if(!fs.existsSync(d)&&fs.existsSync(s))fs.renameSync(s,d);`], { stdio: 'ignore' });
  const policy = createPathPolicy([box.root]);
  let inside = 0;
  let outsideCopies = 0;
  try {
    const end = Date.now() + 3000;
    let n = 0;
    while (Date.now() < end) {
      const destination = join(box.temp, `c${(n += 1)}`);
      try {
        copyVerifiedInput(policy, join(d, 'x.stl'), destination);
        const text = readFileSync(destination, 'utf8');
        if (text === 'AUSSEN') outsideCopies += 1;
        else inside += 1;
      } catch {
        // refused or not found while swapped: fine
      }
      rmSync(destination, { force: true });
      await new Promise((r) => setImmediate(r));
    }
  } finally {
    await new Promise((r) => flipper.on('exit', r));
    box.cleanup();
  }
  assert.equal(outsideCopies, 0, `copied the outside file ${outsideCopies}× (inside ${inside}×)`);
});

test('5: the token path counts as inside when a junction leads into an allowed folder', (t) => {
  const box = sandbox();
  try {
    const alias = join(box.base, 'alias');
    if (!junction(box.root, alias)) {
      t.skip('no junctions here');
      return;
    }
    const policy = createPathPolicy([box.root]);
    assert.equal(isInsideAllowedFolder(policy, join(alias, 'token')), true);
    assert.equal(isInsideAllowedFolder(policy, join(alias, 'neu', 'tiefer', 'token')), true);
    assert.equal(isInsideAllowedFolder(policy, join(box.outside, 'token')), false);
  } finally {
    box.cleanup();
  }
});

function mcpPair(core: HeadlessCore) {
  const input = new PassThrough();
  const output = new PassThrough();
  const lines: unknown[] = [];
  let raw = '';
  output.on('data', (chunk: Buffer) => {
    raw += chunk.toString('utf8');
    let nl: number;
    while ((nl = raw.indexOf('\n')) >= 0) {
      const line = raw.slice(0, nl);
      raw = raw.slice(nl + 1);
      if (line.trim()) lines.push(JSON.parse(line));
    }
  });
  startMcpServer(core, input, output);
  const send = (m: unknown): void => {
    input.write(`${typeof m === 'string' ? m : JSON.stringify(m)}\n`);
  };
  return { input, lines: lines as Array<Record<string, unknown>>, send };
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const alive = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

test('6: notifications/cancelled cancels the job and ends its program', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  const pidFile = join(box.temp, 'pid');
  core.tools.push({
    name: 'test_schlaf', title: 't', description: 't', long: true,
    inputSchema: S.obj({ warten_s: S.num('w') }),
    handler: async (_a, ctx) => ctx.run(process.execPath, ['-e', `require('fs').writeFileSync(${JSON.stringify(pidFile)}, String(process.pid)); setTimeout(()=>{}, 30000)`]),
  });
  const { send, lines, input } = mcpPair(core);
  try {
    send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18' } });
    send({ jsonrpc: '2.0', method: 'notifications/initialized' });
    send({ jsonrpc: '2.0', id: 7, method: 'tools/call', params: { name: 'test_schlaf', arguments: { warten_s: 60 } } });
    for (let i = 0; i < 100 && !existsSync(pidFile); i += 1) await sleep(50);
    const pid = Number(readFileSync(pidFile, 'utf8'));
    send({ jsonrpc: '2.0', method: 'notifications/cancelled', params: { requestId: 7 } });
    const status = () => core.jobs.list().find((j) => j.werkzeug === 'test_schlaf')?.status;
    for (let i = 0; i < 60 && (alive(pid) || status() === 'läuft'); i += 1) await sleep(50);
    assert.equal(alive(pid), false, 'the program is ended');
    assert.equal(status(), 'abgebrochen');
    assert.equal(lines.some((l) => l.id === 7), false, 'a cancelled request gets no answer');
  } finally {
    core.jobs.stopAll();
    input.end();
    box.cleanup();
  }
});

test('8: edits to one scene run one after another', async () => {
  const box = sandbox();
  try {
    const core = coreFor(box.root, box.temp);
    const file = join(box.root, 'zaehler.json');
    writeFileSync(file, JSON.stringify({ n: 0 }));
    await Promise.all(Array.from({ length: 8 }, () => core.withSceneLock(file, async () => {
      const { n } = JSON.parse(readFileSync(file, 'utf8')) as { n: number };
      await sleep(5); // read-modify-write with a gap, the shape of a CLI edit
      writeFileSync(file, JSON.stringify({ n: n + 1 }));
    })));
    assert.equal((JSON.parse(readFileSync(file, 'utf8')) as { n: number }).n, 8);
  } finally {
    box.cleanup();
  }
});

/** A GOO header claiming `w` × `h` pixels and one layer. */
function gooHeader(w: number, h: number): Buffer {
  const pre = Buffer.alloc(194);
  pre.write('V3.0', 0, 'latin1');
  const post = Buffer.alloc(167);
  post.writeUInt32BE(1, 0);
  post.writeUInt16BE(w, 4);
  post.writeUInt16BE(h, 6);
  return Buffer.concat([pre, Buffer.alloc(26912 + 2 + 168200 + 2), post, Buffer.alloc(80)]);
}

test('9: a GOO header with an absurd resolution is refused before anything is allocated', () => {
  assert.throws(() => parseGoo(gooHeader(65535, 65535)), /Auflösung/);
  assert.throws(() => parseGoo(gooHeader(30000, 30000)), /Auflösung/);
  assert.throws(() => parseGoo(Buffer.from('V3.0')), /zu kurz/);
});

test('10 + 17: a broken request target is a 400, a big body a 413, and the server keeps running', async () => {
  const fakeCore = {
    listTools: () => [],
    call: async () => ({ ok: true, data: {} }),
    jobs: { snapshot: () => ({}) },
  } as unknown as HeadlessCore;
  const token = 'a'.repeat(64);
  // The gate compares the Host with the configured port, so take a free port first.
  const probe = createServer();
  await new Promise<void>((r) => probe.listen(0, '127.0.0.1', () => r()));
  const port = (probe.address() as AddressInfo).port;
  await new Promise((r) => probe.close(r));
  const real = createApiServer(fakeCore, token, port);
  await new Promise<void>((r) => real.listen(port, '127.0.0.1', () => r()));
  const raw = (request: string | Buffer) => new Promise<string>((done) => {
    const socket = connect(port, '127.0.0.1');
    let got = '';
    socket.on('data', (c) => { got += c.toString('latin1'); });
    socket.on('error', (e) => done(`FEHLER ${(e as NodeJS.ErrnoException).code}`));
    socket.on('close', () => done(got));
    socket.write(request);
    setTimeout(() => socket.end(), 400);
  });
  const head = (target: string, method = 'GET', extra = '') => `${method} ${target} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nAuthorization: Bearer ${token}\r\n${extra}\r\n`;
  try {
    for (const target of ['http://[', '//%', '/v1/auftraege/%E0%A4%A', '*']) {
      assert.match((await raw(head(target))).split('\r\n')[0], /^HTTP\/1\.1 400/, target);
    }
    const body = Buffer.alloc(MAX_BODY_BYTES * 2, 0x20);
    const big = await raw(Buffer.concat([Buffer.from(head('/v1/werkzeuge/x', 'POST', `Content-Length: ${body.length}\r\n`)), body]));
    assert.match(big.split('\r\n')[0], /^HTTP\/1\.1 413/);
    assert.match((await raw(head('/v1/werkzeuge'))).split('\r\n')[0], /^HTTP\/1\.1 200/);
  } finally {
    real.close();
  }
});

test('11: the job queue is bounded', async () => {
  const jobs = new JobManager(process.env);
  const never = () => new Promise<never>(() => undefined);
  for (let i = 0; i < MAX_WAITING_JOBS; i += 1) jobs.start('lang', never, { queued: true });
  await new Promise((r) => setImmediate(r)); // the first one is running now, the others wait
  jobs.start('lang', never, { queued: true });
  assert.throws(() => jobs.start('lang', never, { queued: true }), JobQueueFullError);
  assert.equal(jobs.list().filter((j) => j.status === 'wartet').length, MAX_WAITING_JOBS);
});

test('13–16: MCP handshake, notifications, batches, progress, line length', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  core.tools.push({
    name: 'test_kurz', title: 't', description: 't', long: true,
    inputSchema: S.obj({ warten_s: S.num('w') }),
    handler: async (_a, ctx) => {
      ctx.progress('a');
      ctx.progress('b');
      ctx.progress('c');
      return { ok: true };
    },
  });
  const { send, lines, input } = mcpPair(core);
  try {
    send({ jsonrpc: '2.0', id: 1, method: 'tools/list' });
    await sleep(50);
    assert.ok((lines.find((l) => l.id === 1) as { error?: unknown }).error, '13: refused before initialize');
    send([{ jsonrpc: '2.0', id: 2, method: 'ping' }]);
    await sleep(50);
    assert.ok((lines.at(-1) as { error?: unknown }).error, '14: no batch before initialize');
    send({ jsonrpc: '2.0', id: 3, method: 'initialize', params: { protocolVersion: '2025-03-26' } });
    await sleep(50);
    const before = lines.length;
    send({ jsonrpc: '2.0', method: 'tools/list' });
    send({ jsonrpc: '2.0', id: { x: 1 }, method: 'ping' });
    await sleep(50);
    assert.equal(lines.length - before, 1, '13: a notification is not answered, a bad id is');
    assert.equal(lines.at(-1)?.id, null);
    send([{ jsonrpc: '2.0', id: 10, method: 'ping' }, { jsonrpc: '2.0', method: 'notifications/initialized' }, { jsonrpc: '2.0', id: 11, method: 'ping' }]);
    await sleep(50);
    const batch = lines.at(-1) as unknown;
    assert.ok(Array.isArray(batch) && batch.length === 2, '14: a batch is answered as one array of its requests');
    send({ jsonrpc: '2.0', id: 20, method: 'tools/call', params: { name: 'test_kurz', arguments: {}, _meta: { progressToken: 'p' } } });
    for (let i = 0; i < 40 && !lines.some((l) => l.id === 20); i += 1) await sleep(25);
    const progress = lines.filter((l) => l.method === 'notifications/progress').map((l) => (l.params as { progress: number }).progress);
    assert.ok(progress.length >= 3 && progress.every((v, i) => i === 0 || v > progress[i - 1]), `15: strictly increasing ${progress.join(',')}`);
    const n = lines.length;
    const chunk = 'x'.repeat(1024 * 1024);
    for (let i = 0; i <= MAX_LINE_BYTES / chunk.length; i += 1) {
      input.write(chunk);
      await sleep(1);
    }
    await sleep(50);
    assert.match(String((lines.slice(n)[0] as { error?: { message?: string } } | undefined)?.error?.message), /zu groß/, '16: refused before the line ends');
    input.write('\n');
    send({ jsonrpc: '2.0', id: 30, method: 'ping' });
    await sleep(50);
    assert.ok(lines.some((l) => l.id === 30), '16: the server keeps reading after the long line');
  } finally {
    input.end();
    box.cleanup();
  }
});

test('1 + 12 + 18: CLI — --mesh-dir-only, --name=value, temp folder removed on failure', async () => {
  const box = sandbox();
  try {
    const cliTemp = join(box.base, 'clitemp');
    mkdirSync(cliTemp);
    const run = (args: string[], extra: Record<string, string> = {}) => {
      try {
        return { ok: true, out: execFileSync(process.execPath, ['--import', 'tsx', 'scripts/dragonfruit-ts-cli.ts', ...args], {
          cwd: REPO, env: env({ TEMP: cliTemp, TMP: cliTemp, TMPDIR: cliTemp, ...extra }), encoding: 'utf8', stdio: 'pipe', windowsHide: true,
        }) };
      } catch (error) {
        return { ok: false, out: String((error as { stderr?: string }).stderr ?? error) };
      }
    };
    const scene = join(box.root, 's.voxl');
    writeFileSync(join(box.root, 'w.stl'), oneTriangleStl());
    assert.ok(run(['scene', 'create', `--output=${scene}`]).ok);
    const added = run(['scene', 'add-model', scene, `--mesh=${join(box.root, 'w.stl')}`, '--name=--scale', '--json']);
    assert.ok(added.ok, added.out);
    assert.equal((JSON.parse(added.out) as { name: string }).name, '--scale', '12: the value stays a value');
    // 1: a scene pointing outside — refused with --mesh-dir-only, read without (unchanged CLI)
    writeFileSync(join(box.outside, 'g.stl'), oneTriangleStl());
    const evil = join(box.root, 'boese.voxl');
    await sceneWithRef(evil, join(box.outside, 'g.stl'));
    const strict = run(['scene', 'place-on-platform', evil, '--id=m1', `--mesh-dir=${box.root}`, '--mesh-dir-only']);
    assert.equal(strict.ok, false);
    assert.match(strict.out, /not a plain file name/);
    assert.ok(run(['scene', 'place-on-platform', evil, '--id=m1', `--mesh-dir=${box.root}`]).ok, 'the normal CLI keeps its lookup');
    // 18: the slicer cannot start — the scratch folder is still removed
    const failed = run(['scene', 'slice', scene, `--output=${join(box.root, 'x.goo')}`], { DRAGONFRUIT_CLI_PATH: join(box.base, 'fehlt.exe') });
    assert.equal(failed.ok, false);
    assert.deepEqual(readdirSync(cliTemp).filter((f) => f.startsWith('df-')), []);
  } finally {
    box.cleanup();
  }
});

test('19: a new token file is readable by the current user only', { skip: !IS_WINDOWS && 'Windows ACL' }, () => {
  const box = sandbox();
  try {
    const file = join(box.base, 'api-token');
    const { token } = loadOrCreateToken(env({ RAYCRAFT_API_TOKEN: '' }), file);
    assert.match(token, /^[0-9a-f]{64}$/);
    const entries = listAccessEntries(file);
    assert.equal(entries.length, 1, `one access entry, got: ${entries.length}`);
  } finally {
    box.cleanup();
  }
});
