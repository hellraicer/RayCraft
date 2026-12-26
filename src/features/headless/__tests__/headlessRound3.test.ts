/**
 * Headless MCP/HTTP core, review round 3 (R8-7). One test per finding; the number in each title
 * is the finding's number in the R8-7 protocol. Finding 4 (junction swap between the last check
 * and the rename) is a documented remaining risk, finding 9 (Aktualisieren_bin.ps1, outside the
 * repository) is tested by tests/r8_mcp/scripts/repro_r3.ts.
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { PassThrough } from 'node:stream';
import { pathToFileURL } from 'node:url';
import test from 'node:test';

import { serializeVoxlDocumentV2 } from '../../scene/voxl/codec-v2';
import {
  germanCliError, germanHiveFailure, hiveNotice, hiveStatusText,
} from '../../../../scripts/headless/germanErrors';
import { listAccessEntries, loadOrCreateToken, systemTool } from '../../../../scripts/headless/httpGuard';
import { startMcpServer } from '../../../../scripts/headless/mcpServer';
import { createPathPolicy } from '../../../../scripts/headless/pathGuard';
import { acquireSceneLock, lockPathFor } from '../../../../scripts/headless/sceneLock';
import { S } from '../../../../scripts/headless/schema';
import { HeadlessCore, JobFiles, defaultConfig, hollowOptionsLikeApp } from '../../../../scripts/headless/tools';

const IS_WINDOWS = process.platform === 'win32';
const REPO = resolve(process.cwd()); // npm test runs from the repository root
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function sandbox() {
  const base = mkdtempSync(join(tmpdir(), 'r8-runde3-'));
  const root = join(base, 'erlaubt');
  const temp = join(base, 'zwischen');
  for (const d of [root, temp]) mkdirSync(d);
  return { base, root, temp, cleanup: () => rmSync(base, { recursive: true, force: true }) };
}

const env = (vars: Record<string, string>): NodeJS.ProcessEnv => ({ ...process.env, ...vars }) as NodeJS.ProcessEnv;
const coreFor = (root: string, temp: string, extra: Record<string, string> = {}) =>
  new HeadlessCore(defaultConfig(env({ RAYCRAFT_HEADLESS_TMP: temp, ...extra }), createPathPolicy([root])));

function oneTriangleStl(): Buffer {
  const buf = Buffer.alloc(84 + 50);
  buf.writeUInt32LE(1, 80);
  [0, 0, 0, 10, 0, 0, 0, 10, 0].forEach((f, k) => buf.writeFloatLE(f, 84 + 12 + k * 4));
  return buf;
}

type ModelSpec = { id: string; name: string; fileName: string; visible?: boolean; plateId?: string; x?: number };
async function writeScene(path: string, models: ModelSpec[], plates?: Array<{ id: string }>): Promise<void> {
  const bytes = await serializeVoxlDocumentV2({
    models: models.map((m) => ({
      id: m.id, name: m.name, visible: m.visible ?? true, color: '#a3a3a3', polygonCount: 1,
      transform: { position: { x: m.x ?? 0, y: 0, z: 0 }, rotation: { x: 0, y: 0, z: 0 }, scale: { x: 1, y: 1, z: 1 } },
      mesh: { mode: 'external-file', fileName: m.fileName },
      ...(m.plateId ? { plateId: m.plateId } : {}),
    })) as never,
    activeModelId: models[0]?.id ?? null,
    selectedModelIds: [],
    ...(plates ? { plates, activePlateId: plates[0].id } : {}),
    supports: { version: 1, meta: { source: 'test', objectCenter: { x: 0, y: 0, z: 0 } }, roots: [], trunks: [], branches: [], leaves: [], braces: [], knots: [] } as never,
  } as never, new Map());
  writeFileSync(path, bytes);
}

function mcpPair(core: HeadlessCore) {
  const input = new PassThrough();
  const output = new PassThrough();
  const lines: Array<Record<string, unknown>> = [];
  let raw = '';
  output.on('data', (chunk: Buffer) => {
    raw += chunk.toString('utf8');
    let nl: number;
    while ((nl = raw.indexOf('\n')) >= 0) {
      const line = raw.slice(0, nl);
      raw = raw.slice(nl + 1);
      if (line.trim()) lines.push(JSON.parse(line) as Record<string, unknown>);
    }
  });
  startMcpServer(core, input, output);
  return { input, lines, send: (m: unknown) => input.write(`${JSON.stringify(m)}\n`) };
}

test('1: the scene lock holds across processes, and an orphaned lock is taken over', async () => {
  const box = sandbox();
  try {
    const file = join(box.root, 'zaehler.voxl');
    writeFileSync(file, '0');
    const child = join(box.base, 'kind.mts');
    const lockModule = pathToFileURL(join(REPO, 'scripts', 'headless', 'sceneLock.ts')).href;
    writeFileSync(child, [
      `import { readFileSync, writeFileSync } from 'node:fs';`,
      `import * as lock from ${JSON.stringify(lockModule)};`,
      `const acquireSceneLock = lock.acquireSceneLock ?? lock.default.acquireSceneLock;`,
      `const file = process.argv[2];`,
      `for (let i = 0; i < 10; i += 1) {`,
      `  const release = await acquireSceneLock(file);`,
      `  const n = Number(readFileSync(file, 'utf8'));`,
      `  await new Promise((r) => setTimeout(r, 5));`,
      `  writeFileSync(file, String(n + 1));`,
      `  release();`,
      `}`,
    ].join('\n'));
    const run = () => new Promise<number>((done) => {
      const p = spawn(process.execPath, ['--import', 'tsx', child, file], { cwd: REPO, stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });
      p.stderr.on('data', (c: Buffer) => process.stderr.write(c));
      p.on('close', (code) => done(code ?? -1));
    });
    assert.deepEqual(await Promise.all([run(), run()]), [0, 0]);
    assert.equal(Number(readFileSync(file, 'utf8')), 20, 'two processes took turns');
    // A lock left by a process that is gone: taken over at once.
    const dead = spawnSync(process.execPath, ['-e', ''], { windowsHide: true }).pid!;
    writeFileSync(lockPathFor(file), JSON.stringify({ pid: dead, host: (await import('node:os')).hostname(), nonce: 'alt', since: '' }));
    const t0 = Date.now();
    const release = await acquireSceneLock(file, { waitMs: 5000 });
    release();
    assert.ok(Date.now() - t0 < 3000, 'the orphaned lock did not block');
    assert.equal(existsSync(lockPathFor(file)), false, 'released lock is gone');
  } finally {
    box.cleanup();
  }
});

test('2: a token file with a foreign explicit right gets an access list with the current user alone', { skip: !IS_WINDOWS && 'Windows ACL' }, () => {
  const box = sandbox();
  try {
    const file = join(box.base, 'api-token');
    loadOrCreateToken(env({ RAYCRAFT_API_TOKEN: '' }), file);
    spawnSync(systemTool('icacls'), [file, '/grant', '*S-1-5-32-545:(R)'], { windowsHide: true });
    assert.equal(listAccessEntries(file).length, 2, 'the foreign right is there before');
    loadOrCreateToken(env({ RAYCRAFT_API_TOKEN: '' }), file);
    const entries = listAccessEntries(file);
    assert.equal(entries.length, 1, `one entry after loading, got ${entries.length}`);
    assert.equal(entries.some((l) => /S-1-5-32-545|Benutzer|Users/i.test(l)), false);
  } finally {
    box.cleanup();
  }
});

test('3: staging asks only for the meshes a tool needs', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  try {
    writeFileSync(join(box.root, 'da.stl'), oneTriangleStl());
    writeFileSync(join(box.root, 'anderes.stl'), oneTriangleStl());
    const scene = join(box.root, 's.voxl');
    await writeScene(scene, [
      { id: 'a', name: 'da', fileName: 'da.stl' },
      { id: 'b', name: 'versteckt', fileName: 'versteckt_fehlt.stl', visible: false },
      { id: 'c', name: 'platte2', fileName: 'platte2_fehlt.stl', plateId: 'plate-2', x: 400 },
      { id: 'd', name: 'anderes', fileName: 'anderes.stl' },
    ], [{ id: 'plate-1' }, { id: 'plate-2' }]);
    // Slicing: what is there is staged, a missing file is only noted; hidden models are skipped.
    let files = new JobFiles(core);
    try {
      const staged = await files.scene(scene, 'szene', { meshes: 'available', write: false });
      assert.deepEqual(readdirSync(staged.dir).sort(), ['anderes.stl', 'da.stl', 's.voxl']);
      assert.deepEqual([...files.missingMeshes.keys()], ['platte2']);
      assert.match(germanCliError(REPO, "Mesh file not found for model 'platte2': tried x", files.missingMeshes), /platte2_fehlt\.stl' fehlt/);
    } finally {
      files.cleanup();
    }
    // Placing one model: only its mesh.
    files = new JobFiles(core);
    try {
      const staged = await files.scene(scene, 'szene', { meshes: { model: 'a' }, write: false });
      assert.deepEqual(readdirSync(staged.dir).sort(), ['da.stl', 's.voxl']);
    } finally {
      files.cleanup();
    }
    // Arranging needs every visible model: the missing one on plate 2 is an error, the hidden one is not asked for.
    files = new JobFiles(core);
    try {
      await assert.rejects(files.scene(scene, 'szene', { meshes: true, write: false }), /platte2_fehlt/);
    } finally {
      files.cleanup();
    }
  } finally {
    core.jobs.stopAll();
    box.cleanup();
  }
});

test('5: a cancel is not blocked by waiting status queries', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  try {
    core.tools.push({
      name: 'test_lang', title: 't', description: 't', long: true, inputSchema: S.obj({ warten_s: S.num('w') }),
      handler: async (_a, ctx) => {
        while (!ctx.cancelled) await sleep(20);
        throw new Error('abgebrochen');
      },
    });
    const started = await core.call('test_lang', { warten_s: 0 });
    const id = (started as { data: { auftrag_id: string } }).data.auftrag_id;
    const waits = Array.from({ length: 12 }, () => core.call('auftrag_status', { auftrag_id: id, warten_s: 30 }));
    await sleep(50);
    const cancel = await core.call('auftrag_abbrechen', { auftrag_id: id });
    assert.equal(cancel.ok, true, JSON.stringify(cancel));
    await Promise.race([Promise.all(waits), sleep(5000)]);
    assert.equal(core.jobs.list().find((j) => j.auftrag_id === id)?.status, 'abgebrochen');
  } finally {
    core.jobs.stopAll();
    box.cleanup();
  }
});

/**
 * A GOO file with `layers` layers of 16 × 8 pixels: header (LayerDefAddress at byte 160 of the
 * second header part), then per layer a 70-byte definition ending in DataLength, the data and a
 * 2-byte delimiter. The layer data is never decoded here.
 */
function tinyGoo(layers: number): Buffer {
  const pre = Buffer.alloc(194);
  pre.write('V3.0', 0, 'latin1');
  const post = Buffer.alloc(167);
  post.writeUInt32BE(layers, 0);
  post.writeUInt16BE(16, 4);
  post.writeUInt16BE(8, 6);
  const headerLength = 194 + 26912 + 2 + 168200 + 2 + 167;
  post.writeUInt32BE(headerLength, 160);
  const parts = [pre, Buffer.alloc(26912 + 2 + 168200 + 2), post];
  for (let i = 0; i < layers; i += 1) {
    const data = Buffer.from([0x55, 0x00, 0xff]);
    const def = Buffer.alloc(70);
    def.writeUInt32BE(data.length, 66);
    parts.push(def, data, Buffer.from([0x0d, 0x0a]));
  }
  return Buffer.concat(parts);
}

test('6: a bad layer index leaves no PNG behind', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  try {
    const goo = join(box.root, 't.goo');
    writeFileSync(goo, tinyGoo(3));
    const out = join(box.root, 'png');
    mkdirSync(out);
    const result = await core.call('ebene_pruefen', { datei: goo, schichten: [0, 1, 99], png_ordner: out, warten_s: 60 })
      .catch((error: Error) => ({ ok: false as const, error: error.message }));
    assert.equal(result.ok, false);
    assert.match((result as { error: string }).error, /Schicht 99 gibt es nicht/);
    assert.deepEqual(readdirSync(out), [], 'nothing published');
  } finally {
    core.jobs.stopAll();
    box.cleanup();
  }
});

test('7 + 8: MCP line limit in bytes; handshake needs protocolVersion and happens once', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp);
  const { send, lines, input } = mcpPair(core);
  try {
    send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} });
    send({ jsonrpc: '2.0', id: 2, method: 'initialize', params: { protocolVersion: '2025-06-18', clientInfo: 'x' } });
    send({ jsonrpc: '2.0', id: 3, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 't', version: '1' } } });
    send({ jsonrpc: '2.0', id: 4, method: 'initialize', params: { protocolVersion: '2025-06-18' } });
    await sleep(50);
    const byId = (id: number) => lines.find((l) => l.id === id) as { result?: unknown; error?: { message: string } } | undefined;
    assert.match(String(byId(1)?.error?.message), /protocolVersion/, '8: missing protocolVersion');
    assert.match(String(byId(2)?.error?.message), /clientInfo/, '8: clientInfo must be an object');
    assert.ok(byId(3)?.result, '8: a valid initialize is answered');
    assert.match(String(byId(4)?.error?.message), /schon/, '8: a second initialize is refused');
    // 7: 3 M "€" are 3 M characters but 9 MB: over the 8 MiB limit, split inside a character.
    const line = Buffer.from(JSON.stringify({ jsonrpc: '2.0', id: 70, method: 'ping', params: { x: '€'.repeat(3_000_000) } }), 'utf8');
    for (let i = 0; i < line.length; i += 1_000_001) {
      input.write(line.subarray(i, i + 1_000_001));
      await sleep(1);
    }
    input.write('\n');
    send({ jsonrpc: '2.0', id: 71, method: 'ping', params: { x: 'ä€😀' } });
    await sleep(100);
    assert.equal(byId(70), undefined, '7: the long line is not answered');
    assert.ok(lines.some((l) => (l.error as { message?: string } | undefined)?.message?.includes('zu groß')), '7: refused as too large');
    assert.ok(byId(71)?.result, '7: a multi-byte line after it is read');
  } finally {
    input.end();
    box.cleanup();
  }
});

test('10: a renamed calibration model is refused headless too, in German for the server', () => {
  const box = sandbox();
  try {
    const cliTemp = join(box.base, 'clitemp');
    mkdirSync(cliTemp);
    const run = (args: string[]) => {
      try {
        return { ok: true, out: execFileSync(process.execPath, ['--import', 'tsx', 'scripts/dragonfruit-ts-cli.ts', ...args], {
          cwd: REPO, env: env({ TEMP: cliTemp, TMP: cliTemp, TMPDIR: cliTemp, DRAGONFRUIT_CLI_PATH: join(box.base, 'fehlt.exe') }), encoding: 'utf8', stdio: 'pipe', windowsHide: true,
        }) };
      } catch (error) {
        return { ok: false, out: String((error as { stderr?: string }).stderr ?? error) };
      }
    };
    const core = coreFor(box.root, box.temp);
    const printer = core.findPrinter('elegoo-saturn-4-ultra-16k-goo');
    const made = run(['calibration', 'foot-cubes', `--output=${box.root}`, '--json']);
    assert.ok(made.ok, made.out);
    const stl = (JSON.parse(made.out) as { stl: string }).stl;
    const scene = join(box.root, 's.voxl');
    assert.ok(run(['scene', 'create', `--output=${scene}`]).ok);
    assert.ok(run(['scene', 'add-model', scene, `--mesh=${stl}`, '--name=umbenannt', '--position=0,0,3']).ok);
    const sliced = run(['scene', 'slice', scene, `--output=${join(box.root, 'k.goo')}`, `--printer=${printer.file}`, `--printer-id=${printer.presetId}`, `--mesh-dir=${box.root}`]);
    assert.equal(sliced.ok, false);
    assert.match(sliced.out, /\(foot-calibration-renamed\)/, sliced.out.slice(-400));
    const german = germanCliError(REPO, sliced.out);
    assert.match(german, /umbenannt/);
    assert.doesNotMatch(german, /renamed/);
  } finally {
    box.cleanup();
  }
});

test('11: hive is off by default, refused elsewhere and explained in German', async () => {
  const box = sandbox();
  const core = coreFor(box.root, box.temp, { RAYCRAFT_HIVE_EXE: join(box.base, 'fehlt', 'raycraft-hive.exe') });
  try {
    const soup = new Float32Array([0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0, 10, 10, 0, 0, 0, 10, 0]);
    assert.equal('hive' in hollowOptionsLikeApp(soup, {}), false, 'off by default');
    const on = hollowOptionsLikeApp(soup, { skalierung: [2, 2, 2] }, true) as { hive?: { cellMm: number; wallMm: number } };
    assert.ok(on.hive && Math.abs(on.hive.cellMm - 6) < 1e-6 && Math.abs(on.hive.wallMm - 0.4) < 1e-6, 'world mm → model mm as in the app');
    await assert.rejects(core.call('modell_stanzen', { eingabe: 'x', ausgabe: 'y', loecher: [{ radius_mm: 1 }], hive: true }), /nur bei modell_aushoehlen/);
    writeFileSync(join(box.root, 'w.stl'), oneTriangleStl());
    const args = { eingabe: join(box.root, 'w.stl'), ausgabe: join(box.root, 'h.stl'), warten_s: 60 };
    const outcome = (a: Record<string, unknown>) => core.call('modell_aushoehlen', a).catch((e: Error) => ({ ok: false as const, error: e.message }));
    assert.match((await outcome({ ...args, hive_loecher: [{ radius_mm: 1, mitte_norm: [0.5, 0.5, 0] }] }) as { error: string }).error, /nur mit hive=true/);
    const uneven = await outcome({ ...args, hive: true, skalierung: [1, 2, 1] });
    assert.match((uneven as { error: string }).error, /gleichmäßig skaliert/);
    const missing = await core.call('modell_aushoehlen', { ...args, hive: true });
    assert.equal(missing.ok, false);
    assert.match((missing as { error: string }).error, /raycraft-hive fehlt/);
    assert.equal(existsSync(join(box.root, 'h.stl')), false);
    assert.match(String(hiveStatusText(REPO, 'blocked_open_face')), /offener Fläche/);
    assert.match(hiveNotice(REPO), /Harz.*5 Pixel.*nicht im Druck erprobt/);
    assert.match(germanHiveFailure('{"ok":false,"code":"invalid_options","message":"hive: x"}', 'f'), /ungültig \(Meldecode invalid_options\)/);
  } finally {
    core.jobs.stopAll();
    box.cleanup();
  }
});
