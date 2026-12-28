import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import type { Duplex } from 'node:stream';
import test from 'node:test';
import { formatSdcpStartLog, handleSdcpV3NetworkOperation, isSameSdcpFile, storeCachedMainboardId } from './sdcpHandlers';

type StartReply = { ack: number } | { ackAfterMs: number } | 'silent';
type Seen = { starts: number; foreignStarts: number; lists: number; statuses: number; startedFile: string; started: boolean };

const BOARD = 'board0001aa';

function sendText(socket: Duplex, text: string): void {
  const body = Buffer.from(text, 'utf8');
  const header = body.length < 126
    ? Buffer.from([0x81, body.length])
    : Buffer.from([0x81, 126, body.length >> 8, body.length & 0xff]);
  socket.write(Buffer.concat([header, body]));
}

/** Text frames from a masked client stream; returns the unread rest. */
function readFrames(buffer: Buffer, onText: (text: string) => void, onClose: () => void): Buffer {
  let rest = buffer;
  while (rest.length >= 2) {
    const opcode = rest[0] & 0x0f;
    let length = rest[1] & 0x7f;
    let offset = 2;
    if (length === 126) {
      if (rest.length < 4) break;
      length = rest.readUInt16BE(2);
      offset = 4;
    }
    if (rest.length < offset + 4 + length) break;
    const mask = rest.subarray(offset, offset + 4);
    const payload = Buffer.from(rest.subarray(offset + 4, offset + 4 + length).map((b, i) => b ^ mask[i % 4]));
    rest = rest.subarray(offset + 4 + length);
    if (opcode === 8) onClose();
    if (opcode === 1) onText(payload.toString('utf8'));
  }
  return rest;
}

/** A stand-in SDCP board on 127.0.0.1: announces its ID on connect, ignores other IDs. */
async function withBoard(
  start: StartReply,
  printsAfterStart: boolean,
  files: string[],
  run: (port: number, seen: Seen) => Promise<void>,
): Promise<void> {
  const seen: Seen = { starts: 0, foreignStarts: 0, lists: 0, statuses: 0, startedFile: '', started: false };
  const server = http.createServer();
  const sockets = new Set<Duplex>();
  server.on('upgrade', (req, socket) => {
    sockets.add(socket);
    const accept = createHash('sha1').update(`${req.headers['sec-websocket-key']}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    sendText(socket, JSON.stringify({ Topic: `sdcp/attributes/${BOARD}`, MainboardID: BOARD, Attributes: {} }));
    let pending: Buffer = Buffer.alloc(0);
    socket.on('error', () => undefined);
    socket.on('close', () => sockets.delete(socket));
    socket.on('data', (chunk: Buffer) => {
      pending = readFrames(Buffer.concat([pending, chunk]), (text) => {
        if (text === 'ping') return sendText(socket, 'pong');
        const request = JSON.parse(text);
        const cmd = request?.Data?.Cmd;
        if (request?.Data?.MainboardID !== BOARD) {
          if (cmd === 128) seen.foreignStarts += 1;
          return;
        }
        const reply = (ack: number, extra: Record<string, unknown> = {}) => sendText(socket, JSON.stringify({
          Topic: `sdcp/response/${BOARD}`,
          Data: { Cmd: cmd, RequestID: request.Data.RequestID, MainboardID: BOARD, Data: { Ack: ack, ...extra } },
        }));
        if (cmd === 0) {
          seen.statuses += 1;
          reply(0);
          const printing = printsAfterStart && seen.started;
          sendText(socket, JSON.stringify({
            Topic: `sdcp/status/${BOARD}`,
            MainboardID: BOARD,
            Status: { CurrentStatus: [printing ? 1 : 0], PrintInfo: { Status: printing ? 3 : 0, Filename: printing ? seen.startedFile : '' } },
          }));
        } else if (cmd === 258) {
          seen.lists += 1;
          reply(0, { FileList: files.map((name) => ({ name, type: 1 })) });
        } else if (cmd === 128) {
          seen.starts += 1;
          seen.startedFile = String(request.Data.Data?.Filename ?? '');
          if (start === 'silent') {
            seen.started = true;
          } else if ('ack' in start) {
            seen.started = start.ack === 0;
            reply(start.ack);
          } else {
            seen.started = true;
            setTimeout(() => reply(0), start.ackAfterMs);
          }
        }
      }, () => socket.end());
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  try {
    await run((server.address() as AddressInfo).port, seen);
  } finally {
    for (const socket of sockets) socket.destroy();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
}

/** The TS backend's plate ID (code units, like `hashPlateIdFromPath` there). */
function plateIdOf(path: string): number {
  let hash = 2_166_136_261;
  for (let i = 0; i < path.length; i += 1) {
    hash ^= path.charCodeAt(i);
    hash = Math.imul(hash, 16_777_619);
  }
  return Math.max(1, (hash >>> 0) & 0x7fffffff);
}

async function startPrint(port: number, extra: Record<string, unknown>): Promise<Record<string, unknown>> {
  const result = await handleSdcpV3NetworkOperation(['sdcp', 'printer', 'start'], { host: '127.0.0.1', port, ...extra });
  return result.body as Record<string, unknown>;
}

const confirmed = (path: string) => ({ plateId: plateIdOf(path), confirmedPath: path });

test('fast answer: cached ID and the confirmed path, no file list', async () => {
  await withBoard({ ack: 0 }, true, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.equal(body.ok, true, JSON.stringify(body));
    assert.equal(body.confirmedBy, 'ack');
    assert.deepEqual([seen.starts, seen.lists, seen.startedFile], [1, 0, '/local/part.goo']);
  });
});

test('slow answer within the wait is confirmed', async () => {
  await withBoard({ ackAfterMs: 1800 }, true, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.equal(body.outcome, 'confirmed', JSON.stringify(body));
    assert.equal(seen.starts, 1);
  });
});

test('no answer, status shows the file printing: success with exactly one start', async () => {
  await withBoard('silent', true, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.deepEqual([body.ok, body.confirmedBy], [true, 'status'], JSON.stringify(body));
    assert.equal(seen.starts, 1);
  });
});

test('no answer and idle: no-answer result with exactly one start', async () => {
  await withBoard('silent', false, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    const began = Date.now();
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.deepEqual([body.ok, body.outcome, body.noAnswer], [false, 'noAnswer', true], JSON.stringify(body));
    assert.equal(seen.starts, 1);
    assert.ok(seen.statuses - 1 >= 1 && seen.statuses - 1 <= 4, String(seen.statuses));
    assert.ok(Date.now() - began < 3200 + 10_000 + 1500);
  });
});

test('a rejection stays a rejection with the printer code', async () => {
  await withBoard({ ack: 1 }, true, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.deepEqual([body.ok, body.outcome, body.printerCode], [false, 'rejected', 1], JSON.stringify(body));
    assert.deepEqual([seen.starts, seen.statuses], [1, 1]);
  });
});

test('a stale cached ID of another device is never used', async () => {
  await withBoard({ ack: 0 }, true, [], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, 'stale0000zz');
    const body = await startPrint(port, confirmed('/local/part.goo'));
    assert.equal(body.ok, true, JSON.stringify(body));
    assert.deepEqual([seen.starts, seen.foreignStarts], [1, 0]);
  });
});

test('file name with space and umlaut starts exactly that file', async () => {
  const wanted = '/local/Teil mit Ümlaut.goo';
  await withBoard({ ack: 0 }, true, ['/local/Teil mit Ümlaut.ctb', wanted], async (port, seen) => {
    storeCachedMainboardId('127.0.0.1', port, BOARD);
    assert.equal((await startPrint(port, confirmed(wanted))).ok, true);
    assert.deepEqual([seen.startedFile, seen.lists], [wanted, 0]);
    // A confirmed path that is not the chosen plate is ignored: the list decides.
    const body = await startPrint(port, { plateId: plateIdOf(wanted), confirmedPath: '/local/Teil mit Ümlaut.ctb' });
    assert.equal(body.ok, true, JSON.stringify(body));
    assert.deepEqual([seen.startedFile, seen.lists, seen.starts], [wanted, 1, 2]);
  });
});

test('start log line names no IP, ID or file', () => {
  const line = formatSdcpStartLog({ outcome: 'no-answer', via: 'status', ack: null, idSource: 'cache', fileList: 'skipped', sent: true, statusProbes: 4, elapsedMs: 13200 });
  assert.match(line, /outcome=no-answer .*mainboardId=cache/);
  for (const forbidden of ['127.0.0.1', BOARD, '.goo', 'token']) assert.ok(!line.includes(forbidden), forbidden);
  assert.ok(isSameSdcpFile('Teil mit Ümlaut.goo', '/local/Teil mit Ümlaut.goo'));
  assert.ok(!isSameSdcpFile('/local/Teil mit Ümlaut.ctb', '/local/Teil mit Ümlaut.goo'));
});
