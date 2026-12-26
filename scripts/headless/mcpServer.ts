/**
 * RayCraft MCP server over stdio, without window and without a running app.
 *
 * No MCP SDK is in the project's dependencies, so this implements the small part of the Model
 * Context Protocol a tool server needs, per the specification (JSON-RPC 2.0, one message per
 * line on stdin/stdout): `initialize`, `notifications/initialized`, `ping`, `tools/list`,
 * `tools/call`, `notifications/cancelled` (which cancels the job and its programs), and
 * `notifications/progress` while a tool runs when the client sent a `progressToken` (strictly
 * increasing). Handshake: requests before `initialize` are refused except `ping`, `tools/call`
 * before `notifications/initialized` too; `initialize`
 * needs `protocolVersion` (text) and, when given, `capabilities`/`clientInfo` as objects; a
 * second `initialize` is refused; `notifications/initialized` before `initialize` is ignored.
 * Notifications are never answered. Batches (JSON arrays) are accepted for protocol 2025-03-26
 * and 2024-11-05 and answered as one array; 2025-06-18 has no batches. A line longer than 8 MiB
 * (counted in bytes, as received) is refused.
 * Logs go to stderr only; stdout carries nothing but protocol.
 *
 * Start: node --import tsx scripts/headless/mcpServer.ts  (RAYCRAFT_HEADLESS_ROOTS must name
 * the allowed folders).
 */
import { createPathPolicy } from './pathGuard';
import { headlessLayout } from './runtimeLayout';
import { ArgumentError } from './schema';
import { HeadlessCore, SERVER_NAME, SERVER_VERSION, defaultConfig } from './tools';

const SUPPORTED_PROTOCOLS = ['2025-06-18', '2025-03-26', '2024-11-05'];
const NO_BATCH_PROTOCOLS = new Set(['2025-06-18']);
/** Longest message line, in bytes as received (UTF-8). */
export const MAX_LINE_BYTES = 8 * 1024 * 1024;

type JsonRpcId = string | number;
type JsonRpcMessage = {
  jsonrpc?: string;
  id?: unknown;
  method?: unknown;
  params?: Record<string, unknown>;
  result?: unknown;
  error?: unknown;
};
type JsonRpcResponse = { jsonrpc: '2.0'; id: JsonRpcId | null; result?: unknown; error?: { code: number; message: string } };

const INSTRUCTIONS =
  'RayCraft ohne Fenster: Modelle prüfen, reparieren, aushöhlen, Löcher stanzen, Szenen bauen, Fuß-Kalibrierwürfel erzeugen, '
  + 'slicen (GOO/CTB) und GOO-Schichten prüfen. Alle Pfade müssen in den erlaubten Ordnern liegen. Lange Werkzeuge geben nach '
  + 'warten_s eine auftrag_id zurück; dann auftrag_status fragen. Es gibt kein Werkzeug, das an einen Drucker sendet.';

function isValidId(id: unknown): id is JsonRpcId {
  return typeof id === 'string' || (typeof id === 'number' && Number.isFinite(id));
}

export function startMcpServer(core: HeadlessCore, input: NodeJS.ReadableStream, output: NodeJS.WritableStream): void {
  const pending = new Map<JsonRpcId, AbortController>();
  let protocol: string | null = null; // set by initialize
  // 'neu' → initialize answered → 'initialisiert' → notifications/initialized → 'bereit'
  let phase: 'neu' | 'initialisiert' | 'bereit' = 'neu';
  const send = (message: unknown): void => {
    output.write(`${JSON.stringify(message)}\n`);
  };
  const result = (id: JsonRpcId, value: unknown): JsonRpcResponse => ({ jsonrpc: '2.0', id, result: value });
  const failure = (id: JsonRpcId | null, code: number, message: string): JsonRpcResponse => ({ jsonrpc: '2.0', id, error: { code, message } });

  /** Handles one message; returns the response for a request, nothing for a notification. */
  const handle = async (msg: JsonRpcMessage): Promise<JsonRpcResponse | undefined> => {
    if (msg === null || typeof msg !== 'object' || Array.isArray(msg) || msg.jsonrpc !== '2.0') {
      return failure(null, -32600, 'Ungültige Anfrage');
    }
    if (msg.method === undefined && ('result' in msg || 'error' in msg)) return undefined; // a response to us
    if (typeof msg.method !== 'string') return failure(isValidId(msg.id) ? msg.id : null, -32600, 'Ungültige Anfrage: method fehlt');
    const isNotification = !('id' in msg) || msg.id === undefined;
    if (isNotification) {
      // Notifications are never answered; only these two mean anything here.
      if (msg.method === 'notifications/cancelled') {
        const target = (msg.params ?? {}).requestId;
        if (isValidId(target)) pending.get(target)?.abort();
      } else if (msg.method === 'notifications/initialized' && phase === 'initialisiert') {
        phase = 'bereit';
      }
      return undefined;
    }
    if (!isValidId(msg.id)) return failure(null, -32600, 'Ungültige Anfrage: id muss Text oder Zahl sein');
    const id = msg.id;
    const params = msg.params ?? {};
    if (msg.method === 'initialize') {
      if (phase !== 'neu') return failure(id, -32600, 'initialize wurde schon ausgeführt; eine Verbindung wird nur einmal initialisiert.');
      const problem = initializeProblem(params);
      if (problem) return failure(id, -32602, `initialize: ${problem}`);
      const asked = params.protocolVersion as string;
      protocol = SUPPORTED_PROTOCOLS.includes(asked) ? asked : SUPPORTED_PROTOCOLS[0];
      phase = 'initialisiert';
      return result(id, {
        protocolVersion: protocol,
        capabilities: { tools: { listChanged: false } },
        serverInfo: { name: SERVER_NAME, title: 'RayCraft headless', version: SERVER_VERSION },
        instructions: INSTRUCTIONS,
      });
    }
    if (msg.method === 'ping') return result(id, {});
    if (protocol === null) return failure(id, -32600, 'Server noch nicht initialisiert: zuerst initialize senden.');
    switch (msg.method) {
      case 'tools/list':
        return result(id, { tools: core.listTools() });
      case 'tools/call':
        // R8-6: no tool runs before the client confirmed the handshake.
        if (phase !== 'bereit') return failure(id, -32600, 'Verbindung noch nicht bereit: nach initialize zuerst notifications/initialized senden.');
        return callTool(id, params);
      default:
        return failure(id, -32601, `Methode nicht unterstützt: ${msg.method}`);
    }
  };

  const callTool = async (id: JsonRpcId, params: Record<string, unknown>): Promise<JsonRpcResponse | undefined> => {
    const name = params.name;
    if (typeof name !== 'string') return failure(id, -32602, 'tools/call: name fehlt');
    if (pending.has(id)) return failure(id, -32600, `Anfrage-id ${String(id)} läuft schon`);
    const meta = params._meta as { progressToken?: string | number } | undefined;
    const progressToken = meta?.progressToken;
    const controller = new AbortController();
    pending.set(id, controller);
    let step = 0; // progress must increase strictly, whatever the clock says
    try {
      const outcome = await core.call(name, params.arguments ?? {}, {
        signal: controller.signal,
        onProgress: progressToken === undefined
          ? undefined
          : ({ message, seconds }) => {
            step += 1;
            send({ jsonrpc: '2.0', method: 'notifications/progress', params: { progressToken, progress: step, message: `${message} (${Math.round(seconds)} s)` } });
          },
      });
      if (controller.signal.aborted) return undefined; // the client gave up on this request
      if (outcome.ok) {
        const structured = outcome.data !== null && typeof outcome.data === 'object' && !Array.isArray(outcome.data)
          ? (outcome.data as Record<string, unknown>)
          : { wert: outcome.data };
        return result(id, { content: [{ type: 'text', text: JSON.stringify(outcome.data, null, 2) }], structuredContent: structured, isError: false });
      }
      return result(id, { content: [{ type: 'text', text: `Fehler: ${outcome.error}` }], isError: true });
    } catch (error) {
      if (controller.signal.aborted) return undefined;
      if (error instanceof ArgumentError) {
        // Wrong arguments are reported back to the model as a tool error it can act on; an
        // unknown tool is a protocol error per the specification.
        if (error.message.startsWith('Unbekanntes Werkzeug')) return failure(id, -32602, error.message);
        return result(id, { content: [{ type: 'text', text: `Fehler in den Argumenten: ${error.message}` }], isError: true });
      }
      return result(id, { content: [{ type: 'text', text: `Fehler: ${error instanceof Error ? error.message : String(error)}` }], isError: true });
    } finally {
      pending.delete(id);
    }
  };

  const onLine = (line: string): void => {
    const text = line.trim();
    if (text.length === 0) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      send(failure(null, -32700, 'JSON nicht lesbar'));
      return;
    }
    if (!Array.isArray(parsed)) {
      void handle(parsed as JsonRpcMessage).then((response) => {
        if (response) send(response);
      });
      return;
    }
    if (parsed.length === 0) {
      send(failure(null, -32600, 'Leerer Batch'));
      return;
    }
    if (protocol === null || NO_BATCH_PROTOCOLS.has(protocol)) {
      send(failure(null, -32600, protocol === null
        ? 'Batch vor initialize ist nicht erlaubt.'
        : `Batches gibt es im Protokoll ${protocol} nicht; einzeln senden.`));
      return;
    }
    void Promise.all(parsed.map((m) => handle(m as JsonRpcMessage))).then((responses) => {
      const answers = responses.filter((r): r is JsonRpcResponse => r !== undefined);
      if (answers.length > 0) send(answers);
    });
  };

  // Our own line splitter: readline would buffer a line of any length.
  // Works on raw bytes: the limit counts bytes as received, and a UTF-8 character split across
  // chunks is decoded only once its line is complete.
  const tooLarge = () => failure(null, -32600, `Nachricht zu groß (höchstens ${MAX_LINE_BYTES / (1024 * 1024)} MiB je Zeile); verworfen.`);
  let parts: Buffer[] = [];
  let partBytes = 0;
  let discarding = false;
  input.on('data', (chunk: Buffer | string) => {
    let data = typeof chunk === 'string' ? Buffer.from(chunk, 'utf8') : chunk;
    while (data.length > 0) {
      const nl = data.indexOf(0x0a);
      if (discarding) {
        if (nl < 0) return;
        discarding = false;
        data = data.subarray(nl + 1);
        continue;
      }
      if (nl < 0) {
        partBytes += data.length;
        if (partBytes > MAX_LINE_BYTES) {
          parts = [];
          partBytes = 0;
          discarding = true;
          send(tooLarge());
        } else {
          parts.push(Buffer.from(data)); // copy: the stream may reuse its chunk
        }
        return;
      }
      const lineBytes = partBytes + nl;
      const line = lineBytes > MAX_LINE_BYTES ? null : Buffer.concat([...parts, data.subarray(0, nl)]).toString('utf8');
      parts = [];
      partBytes = 0;
      data = data.subarray(nl + 1);
      if (line === null) {
        send(tooLarge());
        continue;
      }
      onLine(line);
    }
  });
  const stop = (): void => {
    core.jobs.stopAll();
  };
  input.on('end', stop);
  input.on('close', stop);
}

/** What is wrong with `initialize` parameters, or null. */
function initializeProblem(params: Record<string, unknown>): string | null {
  if (typeof params.protocolVersion !== 'string' || params.protocolVersion.length === 0) return 'protocolVersion fehlt (Text).';
  const isObject = (v: unknown) => v !== null && typeof v === 'object' && !Array.isArray(v);
  if (params.capabilities !== undefined && !isObject(params.capabilities)) return 'capabilities muss ein Objekt sein.';
  if (params.clientInfo !== undefined) {
    const info = params.clientInfo as Record<string, unknown>;
    if (!isObject(info) || typeof info.name !== 'string' || typeof info.version !== 'string') {
      return 'clientInfo muss ein Objekt mit name und version (Text) sein.';
    }
  }
  return null;
}

export function main(): void {
  let core: HeadlessCore;
  try {
    const roots = headlessLayout(process.env, import.meta.url).roots;
    core = new HeadlessCore(defaultConfig(process.env, createPathPolicy(roots)));
  } catch (error) {
    process.stderr.write(`[raycraft-mcp] Start abgebrochen: ${error instanceof Error ? error.message : String(error)}\n`);
    process.exit(2);
  }
  process.stderr.write(`[raycraft-mcp] bereit (stdio), erlaubte Ordner: ${core.config.policy.roots.join('; ')}; Zwischendateien: ${core.config.tempRoot}\n`);
  startMcpServer(core, process.stdin, process.stdout);
}

if (process.argv[1] && /mcpServer\.ts$/.test(process.argv[1])) main();
