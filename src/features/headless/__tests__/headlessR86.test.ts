/**
 * Headless MCP/HTTP core, R8-6 follow-up: a living lock holder is never pushed out (a reused
 * process id is told by its start time), icacls entries are read without the file path, no tool
 * runs before the MCP handshake is complete, and hive codes read in German.
 */
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { hostname, tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough } from 'node:stream';
import test from 'node:test';

import { startMcpServer } from '../../../../scripts/headless/mcpServer';
import { createPathPolicy } from '../../../../scripts/headless/pathGuard';
import { germanHiveFailure, hiveStatusText } from '../../../../scripts/headless/germanErrors';
import { listAccessEntries } from '../../../../scripts/headless/httpGuard';
import { SceneLockTimeoutError, STALE_MS, acquireSceneLock, lockPathFor, processStart } from '../../../../scripts/headless/sceneLock';
import { S } from '../../../../scripts/headless/schema';
import { HeadlessCore, defaultConfig } from '../../../../scripts/headless/tools';

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function sandbox() {
  const base = mkdtempSync(join(tmpdir(), 'r8-6-'));
  const root = join(base, 'erlaubt');
  const temp = join(base, 'zwischen');
  for (const d of [root, temp]) mkdirSync(d);
  return { base, root, temp, cleanup: () => rmSync(base, { recursive: true, force: true }) };
}

test('a living holder on this computer keeps its lock after a stalled heartbeat', async () => {
  const box = sandbox();
  const holder = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], { stdio: 'ignore', windowsHide: true });
  try {
    const file = join(box.root, 'szene.voxl');
    writeFileSync(file, '0');
    const lock = lockPathFor(file);
    const stalled = (Date.now() - STALE_MS - 30_000) / 1000;
    writeFileSync(lock, JSON.stringify({ pid: holder.pid, host: hostname(), nonce: 'lebt', since: '' }));
    utimesSync(lock, stalled, stalled);
    await assert.rejects(acquireSceneLock(file, { waitMs: 800 }), SceneLockTimeoutError);
    assert.equal((JSON.parse(readFileSync(lock, 'utf8')) as { nonce: string }).nonce, 'lebt', 'not pushed out');
    // A holder on another computer is judged by its heartbeat only.
    writeFileSync(lock, JSON.stringify({ pid: holder.pid, host: `${hostname()}-anderer`, nonce: 'fern', since: '' }));
    utimesSync(lock, stalled, stalled);
    const release = await acquireSceneLock(file, { waitMs: 3000 });
    release();
  } finally {
    holder.kill();
    box.cleanup();
  }
});

test('a reused process id is told by its start time; a matching start keeps the lock', async () => {
  const box = sandbox();
  const holder = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], { stdio: 'ignore', windowsHide: true });
  try {
    await sleep(300);
    const own = processStart(process.pid);
    assert.ok(own !== null && Math.abs(own - (Date.now() - process.uptime() * 1000)) < 5000, `own start ${own}`);
    const started = processStart(holder.pid!);
    assert.ok(started !== null, 'start of a living process is known');
    const file = join(box.root, 'szene.voxl');
    writeFileSync(file, '0');
    const lock = lockPathFor(file);
    const stalled = (Date.now() - STALE_MS - 30_000) / 1000;
    const put = (start: number, nonce: string) => {
      writeFileSync(lock, JSON.stringify({ pid: holder.pid, host: hostname(), nonce, since: '', started: start }));
      utimesSync(lock, stalled, stalled);
    };
    put(started, 'derselbe');
    await assert.rejects(acquireSceneLock(file, { waitMs: 800 }), SceneLockTimeoutError);
    assert.equal((JSON.parse(readFileSync(lock, 'utf8')) as { nonce: string }).nonce, 'derselbe', 'same process: kept');
    put(started - 3_600_000, 'frueher');
    const release = await acquireSceneLock(file, { waitMs: 3000 });
    release();
  } finally {
    holder.kill();
    box.cleanup();
  }
});

test('icacls entries never carry the file path (TEMP under C:\\Users)', { skip: process.platform !== 'win32' && 'Windows ACL' }, () => {
  const box = sandbox();
  try {
    const dir = join(box.base, 'Users (F)');
    mkdirSync(dir);
    const file = join(dir, 'probe.txt');
    writeFileSync(file, 'x');
    const entries = listAccessEntries(file);
    assert.ok(entries.length > 0);
    for (const e of entries) {
      assert.ok(!e.includes(box.base) && !e.includes('probe.txt') && /^\S.*:\([A-Z]+\)/.test(e), e);
    }
  } finally {
    box.cleanup();
  }
});

test('mcp: tools/call before notifications/initialized is refused and runs nothing', async () => {
  const box = sandbox();
  const core = new HeadlessCore(defaultConfig({ ...process.env, RAYCRAFT_HEADLESS_TMP: box.temp } as NodeJS.ProcessEnv, createPathPolicy([box.root])));
  let runs = 0;
  core.tools.push({
    name: 'test_zaehler', title: 't', description: 't', long: false,
    inputSchema: S.obj({}),
    handler: async () => {
      runs += 1;
      return { ok: true };
    },
  });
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
  const send = (m: unknown) => input.write(`${JSON.stringify(m)}\n`);
  const answer = async (id: number) => {
    for (let i = 0; i < 80 && !lines.some((l) => l.id === id); i += 1) await sleep(25);
    return lines.find((l) => l.id === id) as { result?: { isError?: boolean }; error?: { message: string } };
  };
  try {
    send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-03-26' } });
    send({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'test_zaehler', arguments: {} } });
    assert.match((await answer(2)).error?.message ?? '', /notifications\/initialized/);
    assert.equal(runs, 0);
    send({ jsonrpc: '2.0', method: 'notifications/initialized' });
    send({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'test_zaehler', arguments: {} } });
    assert.equal((await answer(3)).result?.isError, false);
    assert.equal(runs, 1);
  } finally {
    core.jobs.stopAll();
    input.end();
    box.cleanup();
  }
});

test('hive codes and statuses read in German, with the share as it is', () => {
  const repo = process.cwd(); // npm test runs from the repository root
  const at20 = hiveStatusText(repo, 'filled_too_much', 0.2) ?? '';
  assert.match(at20, /20 % des Hohlraums/);
  assert.doesNotMatch(at20, /größtenteils/);
  assert.match(hiveStatusText(repo, 'filled_too_much', -0.00003) ?? '', /Waben, 0 % des/);
  assert.match(hiveStatusText(repo, 'filled_too_much', Number.NaN) ?? '', /Waben, 0 % des/);
  assert.match(hiveStatusText(repo, 'punch_refused') ?? '', /nicht in den Hive-Körper stanzen/);
  const refused = germanHiveFailure('{"ok":false,"code":"punch_refused","message":"x"}', 'f');
  assert.match(refused, /Ablauflöcher ließen sich nicht.*\(Meldecode punch_refused\)/);
  assert.doesNotMatch(refused, /Fehler 'punch_refused'/);
  assert.doesNotMatch(germanHiveFailure('{"ok":false,"code":"filled_too_much","message":"x"}', 'f'), /Fehler 'filled_too_much'/);
});
