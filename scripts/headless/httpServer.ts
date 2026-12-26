/**
 * RayCraft HTTP API: the same tools as the MCP server, from the same core.
 *
 * Off unless `RAYCRAFT_HEADLESS_API=1`. Listens on 127.0.0.1 only, wants
 * `Authorization: Bearer <token>`, refuses a Host other than this server and any foreign
 * Origin (browser pages, DNS rebinding). Paths only in the allowed folders. The token is never
 * written to a log; the start message names only where it is kept. A malformed request target
 * is a 400, a body over 1 MiB a 413, a full queue a 429 — none of them stops the server.
 *
 *   GET  /v1/werkzeuge                 tools with their argument schemas
 *   POST /v1/werkzeuge/<name>          run a tool, JSON body = arguments
 *   GET  /v1/auftraege/<id>            job status (and result when done)
 */
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { mkdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

import { LOOPBACK_HOST, isAllowedHost, isAllowedOrigin, isApiEnabled, isValidBearer, loadOrCreateToken, parsePort } from './httpGuard';
import { createPathPolicy, isInsideAllowedFolder } from './pathGuard';
import { ArgumentError } from './schema';
import { HeadlessCore, defaultConfig } from './tools';

export const MAX_BODY_BYTES = 1024 * 1024;

class BodyTooLargeError extends Error {}

function sendJson(res: ServerResponse, status: number, body: unknown, close = false): void {
  if (res.headersSent) {
    res.end();
    return;
  }
  const text = JSON.stringify(body, null, 2);
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff',
    ...(close ? { Connection: 'close' } : {}),
  });
  res.end(text);
}

/** A refused body is read on and thrown away (so the client sees the 413), up to this much. */
const MAX_DISCARD_BYTES = 64 * 1024 * 1024;

function readBody(req: IncomingMessage): Promise<unknown> {
  return new Promise((resolveBody, rejectBody) => {
    const chunks: Buffer[] = [];
    let size = 0;
    let tooLarge = false;
    const refuse = (): void => {
      tooLarge = true;
      chunks.length = 0;
      rejectBody(new BodyTooLargeError());
    };
    const declared = Number(req.headers['content-length'] ?? '0');
    if (Number.isFinite(declared) && declared > MAX_BODY_BYTES) refuse();
    req.on('data', (chunk: Buffer) => {
      size += chunk.length;
      if (tooLarge) {
        // Closing while the client still sends would reset the connection before it reads
        // the answer; past the limit the connection is cut anyway.
        if (size > MAX_DISCARD_BYTES) req.socket.destroy();
        return;
      }
      if (size > MAX_BODY_BYTES) {
        refuse();
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => {
      if (tooLarge) return;
      const text = Buffer.concat(chunks).toString('utf8').trim();
      if (text.length === 0) {
        resolveBody({});
        return;
      }
      try {
        resolveBody(JSON.parse(text));
      } catch {
        rejectBody(new ArgumentError('Körper ist kein gültiges JSON'));
      }
    });
    req.on('error', rejectBody);
  });
}

/** The path parts of the request target; `null` when it is not a usable origin-form path. */
function routeParts(target: string | undefined, port: number): string[] | null {
  if (!target || !target.startsWith('/') || target.startsWith('//')) return null;
  try {
    const url = new URL(target, `http://${LOOPBACK_HOST}:${port}`);
    return url.pathname.split('/').filter(Boolean).map((part) => decodeURIComponent(part));
  } catch {
    return null;
  }
}

export function createApiServer(core: HeadlessCore, token: string, port: number): Server {
  const server = createServer((req, res) => {
    void (async () => {
      // Gate first, in this order, and without echoing anything the caller sent.
      if (!isAllowedHost(req.headers.host, port)) {
        sendJson(res, 421, { fehler: 'Host nicht erlaubt' });
        return;
      }
      if (!isAllowedOrigin(req.headers.origin, port)) {
        sendJson(res, 403, { fehler: 'Origin nicht erlaubt' });
        return;
      }
      if (!isValidBearer(req.headers.authorization, token)) {
        res.setHeader('WWW-Authenticate', 'Bearer');
        sendJson(res, 401, { fehler: 'Token fehlt oder ist falsch' });
        return;
      }
      const parts = routeParts(req.url, port);
      if (!parts) {
        sendJson(res, 400, { fehler: 'Ungültiges Anfrageziel. GET /v1/werkzeuge zeigt die Werkzeuge.' });
        return;
      }
      try {
        if (req.method === 'GET' && parts.length === 2 && parts[0] === 'v1' && parts[1] === 'werkzeuge') {
          sendJson(res, 200, { werkzeuge: core.listTools() });
          return;
        }
        if (req.method === 'POST' && parts.length === 3 && parts[0] === 'v1' && parts[1] === 'werkzeuge') {
          const args = await readBody(req);
          const result = await core.call(parts[2], args);
          if (result.ok) sendJson(res, 200, { ok: true, ergebnis: result.data });
          else sendJson(res, result.busy ? 429 : 422, { ok: false, fehler: result.error });
          return;
        }
        if (req.method === 'GET' && parts.length === 3 && parts[0] === 'v1' && parts[1] === 'auftraege') {
          sendJson(res, 200, core.jobs.snapshot(parts[2]));
          return;
        }
        sendJson(res, 404, { fehler: 'Unbekannter Pfad. GET /v1/werkzeuge zeigt die Werkzeuge.' });
      } catch (error) {
        if (error instanceof BodyTooLargeError) {
          // Answer now; the rest of the body is read and dropped (see readBody).
          sendJson(res, 413, { ok: false, fehler: `Anfrage zu groß (höchstens ${MAX_BODY_BYTES} Bytes)` });
          return;
        }
        const message = error instanceof Error ? error.message : String(error);
        const status = error instanceof ArgumentError ? 400 : /^Auftrag '.*' unbekannt/.test(message) ? 404 : 500;
        sendJson(res, status, { ok: false, fehler: message });
      }
    })().catch((error: unknown) => {
      // Last line of defence: a request never takes the server down.
      process.stderr.write(`[raycraft-api] Fehler bei einer Anfrage: ${error instanceof Error ? error.message : String(error)}\n`);
      if (!res.headersSent) sendJson(res, 500, { ok: false, fehler: 'Interner Fehler' });
    });
  });
  // Requests the HTTP parser itself rejects get a 400 instead of a dropped connection.
  server.on('clientError', (_error, socket) => {
    if (socket.writable) socket.end('HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
  });
  return server;
}

function main(): void {
  if (!isApiEnabled(process.env)) {
    process.stderr.write('[raycraft-api] aus. Einschalten mit RAYCRAFT_HEADLESS_API=1 (nur 127.0.0.1, mit Token).\n');
    process.exit(0);
  }
  try {
    const roots = (process.env.RAYCRAFT_HEADLESS_ROOTS ?? '').split(';').filter((r) => r.trim().length > 0);
    const core = new HeadlessCore(defaultConfig(process.env, createPathPolicy(roots)));
    const port = parsePort(process.env);
    const tokenFile = resolve(process.env.RAYCRAFT_API_TOKEN_FILE ?? join(homedir(), '.raycraft', 'headless-api-token'));
    const tokenFromEnv = Boolean(process.env.RAYCRAFT_API_TOKEN);
    if (!tokenFromEnv) {
      // The tools can read inside the allowed folders; the token must not live there, also not
      // through a junction or link that leads into one.
      if (isInsideAllowedFolder(core.config.policy, tokenFile)) {
        throw new Error('Die Token-Datei darf nicht in einem erlaubten Ordner liegen (RAYCRAFT_API_TOKEN_FILE).');
      }
      mkdirSync(dirname(tokenFile), { recursive: true });
    }
    const { token, source } = loadOrCreateToken(process.env, tokenFile);
    const server = createApiServer(core, token, port);
    server.listen(port, LOOPBACK_HOST, () => {
      process.stderr.write(`[raycraft-api] bereit auf http://${LOOPBACK_HOST}:${port} (Token aus ${source}); erlaubte Ordner: ${core.config.policy.roots.join('; ')}; Zwischendateien: ${core.config.tempRoot}\n`);
    });
    const stop = (): void => {
      core.jobs.stopAll();
      server.close(() => process.exit(0));
    };
    process.on('SIGINT', stop);
    process.on('SIGTERM', stop);
  } catch (error) {
    process.stderr.write(`[raycraft-api] Start abgebrochen: ${error instanceof Error ? error.message : String(error)}\n`);
    process.exit(2);
  }
}

if (process.argv[1] && /httpServer\.ts$/.test(process.argv[1])) main();
