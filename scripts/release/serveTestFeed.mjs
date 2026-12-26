#!/usr/bin/env node
/**
 * Serve a folder (latest.json + installer) on 127.0.0.1 for the local updater
 * test. Binds to loopback only; nothing leaves this PC.
 *
 *   node scripts/release/serveTestFeed.mjs <folder> [port=8765]
 *
 * The app reads it only when it is a TEST build
 *   (cargo feature `updater-test-feed`, or a debug build)
 * and started with RAYCRAFT_UPDATER_TEST_FEED=http://127.0.0.1:<port>/latest.json.
 * A release build has no code that reads that variable. Release builds also
 * refuse http endpoints unless the test-only overlay
 * `scripts/release/updater-test-feed.conf.json` was used for the build.
 * The signature is always checked against the pubkey in tauri.conf.json.
 */
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';

const dir = path.resolve(process.argv[2] ?? '.');
const port = Number(process.argv[3] ?? 8765);

const server = http.createServer((req, res) => {
  const name = decodeURIComponent(new URL(req.url ?? '/', 'http://127.0.0.1').pathname).replace(/^\/+/, '');
  const file = path.join(dir, name);
  if (!name || name.includes('..') || path.dirname(file) !== dir || !fs.existsSync(file)) {
    res.writeHead(404).end('not found');
    console.log(`404 ${name}`);
    return;
  }
  const type = name.endsWith('.json') ? 'application/json' : 'application/octet-stream';
  res.writeHead(200, { 'content-type': type, 'content-length': fs.statSync(file).size });
  fs.createReadStream(file).pipe(res);
  console.log(`200 ${name}`);
});

server.listen(port, '127.0.0.1', () => {
  console.log(`test feed: http://127.0.0.1:${port}/latest.json  (folder ${dir}, PID ${process.pid})`);
});
