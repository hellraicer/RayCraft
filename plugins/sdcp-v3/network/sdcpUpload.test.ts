import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import test from 'node:test';
import { uploadPrintJobWithProgress } from './index';
import { handleSdcpV3NetworkOperation, isSdcpUploadedFile, resolveSdcpStartFilename } from './sdcpHandlers';

type ReceivedPart = { md5: string; check: string; offset: number; uuid: string; totalSize: number; fileName: string; bytes: Uint8Array };

async function withTestPrinter(
  reply: (part: ReceivedPart) => string,
  run: (hostUrl: string, parts: ReceivedPart[]) => Promise<void>,
): Promise<void> {
  const parts: ReceivedPart[] = [];
  const server = http.createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => chunks.push(chunk));
    req.on('end', async () => {
      const form = await new Request('http://127.0.0.1/', {
        method: 'POST',
        headers: { 'content-type': String(req.headers['content-type']) },
        body: Buffer.concat(chunks),
      }).formData();
      const file = form.get('File') as File;
      const part: ReceivedPart = {
        md5: String(form.get('S-File-MD5')),
        check: String(form.get('Check')),
        offset: Number(form.get('Offset')),
        uuid: String(form.get('Uuid')),
        totalSize: Number(form.get('TotalSize')),
        fileName: file.name,
        bytes: new Uint8Array(await file.arrayBuffer()),
      };
      parts.push(part);
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(reply(part));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address() as AddressInfo;

  const realFetch = globalThis.fetch;
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input) !== '/api/network/plugin') return realFetch(input, init);
    const payload = JSON.parse(String(init?.body)) as Record<string, unknown>;
    const result = await handleSdcpV3NetworkOperation(String(payload.operation).split('/'), payload);
    return new Response(JSON.stringify(result.body), { status: result.status });
  }) as typeof fetch;

  try {
    await run(`http://127.0.0.1:${port}`, parts);
  } finally {
    globalThis.fetch = realFetch;
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
}

const SUCCESS = '{"code":"000000","messages":null,"data":null,"success":true}';
const noop = () => {};
const callbacks = { onProgress: noop, onStatusUpdate: noop };

function sampleFile(size: number): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(size);
  for (let i = 0; i < size; i += 1) bytes[i] = (i * 131 + 17) & 0xff;
  return bytes;
}

for (const fileName of ['part.goo', 'part.ctb']) {
  test(`upload keeps ${fileName}, sends the whole-file MD5 with Check=1 and one Uuid`, async () => {
    const bytes = sampleFile(2 * 1024 * 1024 + 12_345);
    await withTestPrinter(() => SUCCESS, async (hostUrl, parts) => {
      const result = await uploadPrintJobWithProgress({
        hostUrl, zipBlob: new Blob([bytes]), path: 'part', fileName, profileId: '', callbacks,
      });
      assert.equal(result.ok, true);
      assert.equal(parts.length, 3);
      const md5 = createHash('md5').update(bytes).digest('hex');
      const assembled = new Uint8Array(bytes.length);
      for (const part of parts) {
        assert.equal(part.fileName, fileName);
        assert.equal(part.md5, md5);
        assert.equal(part.check, '1');
        assert.equal(part.uuid, parts[0].uuid);
        assert.equal(part.totalSize, bytes.length);
        assembled.set(part.bytes, part.offset);
      }
      assert.deepEqual(parts.map((part) => part.offset), [0, 1024 * 1024, 2 * 1024 * 1024]);
      assert.deepEqual(assembled, bytes);
    });
  });
}

test('upload stops when the printer answers HTTP 200 with success:false', async () => {
  const refusal = '{"code":"111111","success":false,"messages":[{"field":"common_field","message":-2}]}';
  await withTestPrinter((part) => (part.offset === 0 ? SUCCESS : refusal), async (hostUrl, parts) => {
    await assert.rejects(
      uploadPrintJobWithProgress({ hostUrl, zipBlob: new Blob([sampleFile(3 * 1024 * 1024)]), path: 'p', fileName: 'p.goo', profileId: '', callbacks }),
      /1048576/,
    );
    assert.equal(parts.length, 2);
  });
});

test('upload stops when the printer answer cannot be read', async () => {
  await withTestPrinter(() => '<html>busy</html>', async (hostUrl, parts) => {
    await assert.rejects(
      uploadPrintJobWithProgress({ hostUrl, zipBlob: new Blob([sampleFile(2 * 1024 * 1024)]), path: 'p', fileName: 'p.goo', profileId: '', callbacks }),
    );
    assert.equal(parts.length, 1);
  });
});

test('upload refuses a file name without extension instead of guessing one', async () => {
  await withTestPrinter(() => SUCCESS, async (hostUrl, parts) => {
    await assert.rejects(
      uploadPrintJobWithProgress({ hostUrl, zipBlob: new Blob([sampleFile(10)]), path: 'p', fileName: 'p', profileId: '', callbacks }),
    );
    assert.equal(parts.length, 0);
  });
});

test('isSdcpUploadedFile matches only the exact name, extension included', () => {
  assert.equal(isSdcpUploadedFile('/local/part.goo', 'part.goo'), true);
  assert.equal(isSdcpUploadedFile('/local/part.goo', '/local/part.goo'), true);
  assert.equal(isSdcpUploadedFile('/local/part.ctb', 'part.goo'), false);
  assert.equal(isSdcpUploadedFile('/local/part.goo.bak', 'part.goo'), false);
  assert.equal(isSdcpUploadedFile('/local/my_part.goo', 'part.goo'), false);
  assert.equal(isSdcpUploadedFile('/local/Part.goo', 'part.goo'), false);
  assert.equal(isSdcpUploadedFile('/usb/part.goo', '/local/part.goo'), false);
});

test('print start keeps the extension it was given and never appends .ctb', async () => {
  assert.equal(await resolveSdcpStartFilename({ jobName: 'part.goo' }, '127.0.0.1', 1, 'mb'), 'part.goo');
  assert.equal(await resolveSdcpStartFilename({ jobName: 'part.ctb' }, '127.0.0.1', 1, 'mb'), 'part.ctb');
  assert.equal(await resolveSdcpStartFilename({ jobName: 'part' }, '127.0.0.1', 1, 'mb'), '');
  assert.equal(await resolveSdcpStartFilename({ filename: '/local/part.goo' }, '127.0.0.1', 1, 'mb'), '/local/part.goo');
});
