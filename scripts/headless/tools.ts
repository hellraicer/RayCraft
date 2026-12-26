/**
 * The headless RayCraft core: one list of tools, used unchanged by the MCP server (stdio) and
 * the HTTP API. Every tool runs the same programs the CLIs run — `dragonfruit-mesh-repair`
 * (analyze, repair, hollow, punch), `dragonfruit-cli` (formats) and `dragonfruit-ts-cli`
 * (scene, foot calibration, `scene slice`) — so a slice here is a `scene slice`.
 *
 * Files: no program ever sees a caller's path. Each job gets a private folder under the
 * temporary root (outside the allowed folders); inputs are copied there after a check that
 * holds against swapped junctions, results are written there and published into the allowed
 * folder only when the tool succeeds (`publishFile`: new file, checked, renamed over the target).
 * A scene is staged with the meshes it references, each a plain file name in the scene's folder,
 * and the CLI is told to read nothing else (`--mesh-dir-only`). Edits to one scene run one after
 * another and replace the file atomically.
 *
 * Hive (`modell_aushoehlen` with `hive: true`, off by default) runs RayCraft's own AGPL program
 * `raycraft-hive` (rust/dragonfruit-hive-infill), the same path as the app; the MIT
 * `dragonfruit-mesh-repair` knows no hive and only says where to find it.
 *
 * There is no tool that sends anything to a printer, and nothing here talks to a running app.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as THREE from 'three';

import { buildApplyHollowOptions, hiveScaleIsUniform } from '../../src/features/hollowing/hollowApplyOptions';
import { parseVoxlAuto } from '../../src/features/scene/voxl/codec';
import { germanCliError, germanHiveFailure, hiveNotice, hiveStatusText, hiveUnevenScaleText } from './germanErrors';
import { decodeGooLayer, encodeGreyPng, layerStats, parseGoo } from './gooReader';
import { JobManager, JobQueueFullError, type JobContext, type JobSnapshot } from './jobs';
import { readSoup, soupBounds, soupBytes } from './meshSoup';
import {
  copyVerifiedInput, isInsideAllowedFolder, isPlainFileName, publishFile, readVerified,
  resolveReadPath, resolveWriteFolder, resolveWritePath, type PathPolicy,
} from './pathGuard';
import { acquireSceneLock } from './sceneLock';
import { ArgumentError, S, validateArguments, type JsonSchema } from './schema';

export const SERVER_NAME = 'raycraft-headless';
export const SERVER_VERSION = '0.3.0';

/** Largest GOO file `ebene_pruefen` reads into memory. */
const MAX_GOO_BYTES = 2 * 1024 * 1024 * 1024 - 1;

export type HeadlessConfig = {
  repoDir: string;
  meshRepairExe: string;
  /** RayCraft's AGPL hive program (`raycraft-hive`); used only for `hive: true`. */
  hiveExe: string;
  dragonfruitCliExe: string;
  nodeExe: string;
  policy: PathPolicy;
  /** Where the jobs' private folders live; must not be inside an allowed folder. */
  tempRoot: string;
  env: NodeJS.ProcessEnv;
};

/** `busy`: the queue is full, try again later. */
export type ToolResult = { ok: true; data: unknown } | { ok: false; error: string; busy?: boolean };

export type ToolDefinition = {
  name: string;
  title: string;
  description: string;
  inputSchema: JsonSchema;
  /** Long tools run as a job and honour `warten_s`. */
  long: boolean;
  /**
   * Control tools (status, list, cancel) run at once, outside the job limits, so a full set of
   * waiting status queries never blocks a cancel.
   */
  control?: boolean;
  handler: (args: Record<string, unknown>, ctx: JobContext, core: HeadlessCore) => Promise<unknown>;
};

const DEFAULT_WAIT_S = 25;
const MAX_WAIT_S = 540;

const WAIT_ARG: JsonSchema = S.num(
  'Wie lange auf das Ergebnis gewartet wird (Sekunden, Standard 25). Läuft es länger, kommt eine auftrag_id zurück; dann mit auftrag_status nachfragen.',
  { minimum: 0, maximum: MAX_WAIT_S },
);

export function defaultConfig(env: NodeJS.ProcessEnv, policy: PathPolicy): HeadlessConfig {
  const repoDir = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
  const exe = process.platform === 'win32' ? '.exe' : '';
  return {
    repoDir,
    meshRepairExe: env.RAYCRAFT_MESH_REPAIR_EXE
      ? resolve(env.RAYCRAFT_MESH_REPAIR_EXE)
      : join(repoDir, 'rust', 'dragonfruit-mesh-repair', 'target', 'release', `dragonfruit-mesh-repair${exe}`),
    hiveExe: env.RAYCRAFT_HIVE_EXE
      ? resolve(env.RAYCRAFT_HIVE_EXE)
      : join(repoDir, 'rust', 'dragonfruit-hive-infill', 'target', 'release', `raycraft-hive${exe}`),
    dragonfruitCliExe: env.DRAGONFRUIT_CLI_PATH
      ? resolve(env.DRAGONFRUIT_CLI_PATH)
      : join(repoDir, 'rust', 'dragonfruit-cli', 'target', 'release', `dragonfruit-cli${exe}`),
    nodeExe: process.execPath,
    policy,
    tempRoot: resolve(env.RAYCRAFT_HEADLESS_TMP && env.RAYCRAFT_HEADLESS_TMP.trim() ? env.RAYCRAFT_HEADLESS_TMP : join(tmpdir(), 'raycraft-headless')),
    env,
  };
}

/** The last JSON object a CLI printed on stdout. */
function lastJson(stdout: string): unknown {
  const trimmed = stdout.trim();
  try {
    return JSON.parse(trimmed);
  } catch {
    const start = trimmed.lastIndexOf('\n{');
    if (start >= 0) return JSON.parse(trimmed.slice(start + 1));
    throw new Error(`Ausgabe ist kein JSON: ${trimmed.slice(0, 300)}`);
  }
}

function str(args: Record<string, unknown>, key: string): string | undefined {
  const v = args[key];
  return typeof v === 'string' ? v : undefined;
}
function num(args: Record<string, unknown>, key: string): number | undefined {
  const v = args[key];
  return typeof v === 'number' ? v : undefined;
}
function vec(args: Record<string, unknown>, key: string): [number, number, number] | undefined {
  const v = args[key];
  return Array.isArray(v) ? (v as [number, number, number]) : undefined;
}

/**
 * A CLI option with its value in one argument (`--name=value`), so a value that starts with
 * `-` (a model named `--scale`) is never read as an option.
 */
function opt(name: string, value: string | number): string {
  return `--${name}=${value}`;
}

function requireExt(path: string, allowed: readonly string[], what: string): void {
  const ext = extname(path).toLowerCase();
  if (!allowed.includes(ext)) throw new ArgumentError(`${what}: Endung ${allowed.join(' oder ')} erwartet (nicht '${ext || 'keine'}')`);
}

type PrinterEntry = {
  presetId: string;
  name: string;
  manufacturer?: string;
  outputFormat: string;
  resolution: string;
  file: string;
};

export class HeadlessCore {
  readonly jobs: JobManager;
  readonly tools: ToolDefinition[];
  private printersCache: { entries: PrinterEntry[]; raw: Map<string, unknown> } | null = null;
  private readonly sceneLocks = new Map<string, Promise<void>>();

  constructor(readonly config: HeadlessConfig) {
    mkdirSync(config.tempRoot, { recursive: true });
    if (isInsideAllowedFolder(config.policy, config.tempRoot)) {
      throw new Error(`Der Ordner für Zwischendateien darf nicht in einem erlaubten Ordner liegen: ${config.tempRoot} (RAYCRAFT_HEADLESS_TMP).`);
    }
    this.jobs = new JobManager(config.env);
    this.tools = buildTools();
  }

  listTools(): Array<Pick<ToolDefinition, 'name' | 'title' | 'description' | 'inputSchema'>> {
    return this.tools.map(({ name, title, description, inputSchema }) => ({ name, title, description, inputSchema }));
  }

  /**
   * Runs a tool. Argument errors throw `ArgumentError` (a protocol error for the caller);
   * failures while running come back as `{ ok: false }` with a German message. An aborted
   * `signal` (the client cancelled) cancels the job itself, child processes included.
   */
  async call(
    name: string,
    rawArgs: unknown,
    options: { onProgress?: (snapshot: { message: string; seconds: number }) => void; signal?: AbortSignal } = {},
  ): Promise<ToolResult> {
    const tool = this.tools.find((t) => t.name === name);
    if (!tool) throw new ArgumentError(`Unbekanntes Werkzeug '${name}'.`);
    const args = (rawArgs ?? {}) as Record<string, unknown>;
    if (args && typeof args === 'object' && 'hive' in args && name !== 'modell_aushoehlen') {
      throw new ArgumentError("Feld 'hive' gibt es nur bei modell_aushoehlen (Hive unter breiten Decken, Modus cavity).");
    }
    validateArguments(tool.inputSchema, args);

    if (tool.control) {
      const ctx: JobContext = {
        run: () => Promise.reject(new Error('Steuerbefehle starten keine Programme.')),
        progress: () => undefined,
        get cancelled() {
          return options.signal?.aborted ?? false;
        },
      };
      try {
        return { ok: true, data: await tool.handler(args, ctx, this) };
      } catch (error) {
        return { ok: false, error: error instanceof Error ? error.message : String(error) };
      }
    }

    let id: string;
    try {
      // Short tools do not queue behind a running slice, so a status query always answers.
      id = this.jobs.start(tool.name, (ctx) => tool.handler(args, ctx, this), { queued: tool.long });
    } catch (error) {
      if (error instanceof JobQueueFullError) return { ok: false, error: error.message, busy: true };
      throw error;
    }
    const onAbort = (): void => {
      this.jobs.cancel(id);
    };
    if (options.signal?.aborted) onAbort();
    options.signal?.addEventListener('abort', onAbort, { once: true });
    try {
      const started = Date.now();
      const snap = await this.jobs.wait(
        id,
        tool.long ? (num(args, 'warten_s') ?? DEFAULT_WAIT_S) : MAX_WAIT_S,
        tool.long && options.onProgress ? (message) => options.onProgress!({ message, seconds: (Date.now() - started) / 1000 }) : undefined,
        options.signal,
      );
      return toResult(snap);
    } finally {
      options.signal?.removeEventListener('abort', onAbort);
    }
  }

  // --- helpers used by the tools -------------------------------------------------------

  readPath(input: unknown, what: string): string {
    if (typeof input !== 'string') throw new ArgumentError(`${what}: Pfad fehlt`);
    return wrapPath(() => resolveReadPath(this.config.policy, input));
  }

  writePath(input: unknown, what: string): string {
    if (typeof input !== 'string') throw new ArgumentError(`${what}: Pfad fehlt`);
    return wrapPath(() => resolveWritePath(this.config.policy, input));
  }

  writeFolder(input: unknown, what: string): string {
    if (typeof input !== 'string') throw new ArgumentError(`${what}: Ordner fehlt`);
    return wrapPath(() => resolveWriteFolder(this.config.policy, input));
  }

  /**
   * Runs `fn` while no other tool works on the same scene file: tools of this server take turns
   * in order, and the lock file beside the scene (`sceneLock.ts`) keeps other server processes
   * out as well.
   */
  async withSceneLock<T>(scenePath: string, fn: () => Promise<T>, ctx?: JobContext): Promise<T> {
    const key = process.platform === 'win32' ? scenePath.toLowerCase() : scenePath;
    const previous = this.sceneLocks.get(key) ?? Promise.resolve();
    let release!: () => void;
    const mine = new Promise<void>((done) => {
      release = done;
    });
    const tail = previous.then(() => mine);
    this.sceneLocks.set(key, tail);
    await previous;
    try {
      const releaseFile = await acquireSceneLock(scenePath, {
        cancelled: () => ctx?.cancelled ?? false,
        onWait: (message) => ctx?.progress(message),
      });
      try {
        return await fn();
      } finally {
        releaseFile();
      }
    } finally {
      release();
      if (this.sceneLocks.get(key) === tail) this.sceneLocks.delete(key);
    }
  }

  meshRepair(ctx: JobContext, files: JobFiles, args: readonly string[]) {
    return ctx.run(this.config.meshRepairExe, args, { cwd: files.dir, env: files.childEnv(this.config.env) });
  }

  /** Runs `raycraft-hive`; its refusals (JSON on stdout, exit code 2/64) come back in German. */
  async hive(ctx: JobContext, files: JobFiles, args: readonly string[]): Promise<Record<string, unknown>> {
    if (!existsSync(this.config.hiveExe)) {
      throw new Error(`Hive ist hier nicht eingerichtet: Das Programm raycraft-hive fehlt (${this.config.hiveExe}). `
        + 'Aktualisieren_bin.ps1 ausführen oder RAYCRAFT_HIVE_EXE setzen, oder ohne hive aushöhlen.');
    }
    try {
      return lastJson((await ctx.run(this.config.hiveExe, args, { cwd: files.dir, env: files.childEnv(this.config.env) })).stdout) as Record<string, unknown>;
    } catch (error) {
      if (error instanceof Error && error.message === 'abgebrochen') throw error;
      const stdout = (error as { stdout?: unknown }).stdout;
      throw new Error(germanHiveFailure(typeof stdout === 'string' ? stdout : '', error instanceof Error ? error.message : String(error)));
    }
  }

  dragonfruitCli(ctx: JobContext, args: readonly string[]) {
    return ctx.run(this.config.dragonfruitCliExe, args);
  }

  /** Runs the TypeScript CLI; a refusal it explains comes back in German. */
  async tsCli(ctx: JobContext, files: JobFiles, args: readonly string[]) {
    const script = join(this.config.repoDir, 'scripts', 'dragonfruit-ts-cli.ts');
    try {
      return await ctx.run(this.config.nodeExe, ['--import', 'tsx', script, ...args], {
        cwd: this.config.repoDir,
        env: { ...files.childEnv(this.config.env), DRAGONFRUIT_CLI_PATH: this.config.dragonfruitCliExe },
      });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      const german = germanCliError(this.config.repoDir, message, files.missingMeshes);
      if (german === message) throw error;
      throw new Error(german);
    }
  }

  printers(): { entries: PrinterEntry[]; raw: Map<string, unknown> } {
    if (this.printersCache) return this.printersCache;
    const entries: PrinterEntry[] = [];
    const raw = new Map<string, unknown>();
    const pluginsDir = join(this.config.repoDir, 'plugins');
    for (const plugin of readdirSync(pluginsDir)) {
      const dir = join(pluginsDir, plugin, 'printers');
      if (!existsSync(dir)) continue;
      for (const file of readdirSync(dir).filter((f) => f.endsWith('.json'))) {
        const path = join(dir, file);
        const parsed = JSON.parse(readFileSync(path, 'utf8')) as unknown;
        for (const item of Array.isArray(parsed) ? parsed : [parsed]) {
          const p = item as { presetId?: string; name?: string; manufacturer?: string; display?: { outputFormat?: string; resolutionX?: number; resolutionY?: number } };
          if (!p.presetId || !p.name) continue;
          entries.push({
            presetId: p.presetId,
            name: p.name,
            manufacturer: p.manufacturer,
            outputFormat: p.display?.outputFormat ?? '?',
            resolution: `${p.display?.resolutionX ?? '?'}x${p.display?.resolutionY ?? '?'}`,
            file: path,
          });
          raw.set(p.presetId, item);
        }
      }
    }
    this.printersCache = { entries, raw };
    return this.printersCache;
  }

  findPrinter(key: string): PrinterEntry {
    const { entries } = this.printers();
    const lower = key.toLowerCase();
    const hit = entries.find((e) => e.presetId === key) ?? entries.find((e) => e.name.toLowerCase() === lower);
    if (!hit) {
      throw new ArgumentError(`Drucker '${key}' nicht gefunden. drucker_auflisten zeigt die Kennungen (presetId).`);
    }
    return hit;
  }
}

/**
 * One job's private folder: checked copies of the inputs, the results before they are
 * published, and the CLI's own temporary files. Removed when the job ends, also on error.
 */
export class JobFiles {
  readonly dir: string;
  private counter = 0;
  private readonly outputs: Array<{ staged: string; target: string }> = [];
  private sceneDir: string | null = null;
  /** Models whose mesh was left out of a lenient staging, with the reason (German). */
  readonly missingMeshes = new Map<string, string>();

  constructor(private readonly core: HeadlessCore) {
    this.dir = mkdtempSync(join(core.config.tempRoot, 'auftrag-'));
  }

  private get policy(): PathPolicy {
    return this.core.config.policy;
  }

  private fresh(name: string): string {
    this.counter += 1;
    return join(this.dir, `${this.counter}_${name}`);
  }

  /** Child processes keep their temporary files in this job's folder. */
  childEnv(base: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
    return { ...base, TEMP: this.dir, TMP: this.dir, TMPDIR: this.dir };
  }

  /** A checked private copy of an input file. */
  input(arg: unknown, what: string): string {
    const real = this.core.readPath(arg, what);
    const destination = this.fresh(basename(real));
    wrapPath(() => copyVerifiedInput(this.policy, real, destination));
    return destination;
  }

  /** A result: the target is checked now, written in the job folder, published on success. */
  output(arg: unknown, what: string, extensions?: readonly string[]): { staged: string; target: string } {
    const target = this.core.writePath(arg, what);
    if (extensions) requireExt(target, extensions, what);
    const staged = this.fresh(basename(target));
    this.outputs.push({ staged, target });
    return { staged, target };
  }

  /**
   * Stages a scene: the .voxl and the external meshes the tool needs, each of which must be a
   * plain file name in the scene's folder and passes the same checks as any input. `meshes`:
   * - `false`: none;
   * - `true`: every visible model's (arranging needs them all) — a missing one is an error;
   * - `{ model }`: that model's only;
   * - `'available'`: every visible model's that is there; the others are noted in
   *   `missingMeshes` and the CLI (reading only the staged folder) refuses only if the plate it
   *   slices needs one. Hidden models never need a mesh.
   * With `write`, the staged scene replaces the original when the tool succeeds.
   */
  async scene(
    arg: unknown,
    what: string,
    options: { meshes: boolean | 'available' | { model: string }; write: boolean },
  ): Promise<{ staged: string; dir: string; original: string }> {
    const original = this.core.readPath(arg, what);
    requireExt(original, ['.voxl'], what);
    const dir = this.sceneFolder();
    const staged = join(dir, basename(original));
    wrapPath(() => copyVerifiedInput(this.policy, original, staged));
    const wanted = options.meshes;
    if (wanted !== false) {
      const parsed = await parseVoxlAuto(readFileSync(staged));
      const folder = dirname(original);
      for (const model of parsed.document.models) {
        if (typeof wanted === 'object' ? model.id !== wanted.model : !model.visible) continue;
        const embedded = parsed.meshBytes.has(model.id) || (parsed.originalMeshBytes?.has(model.id) ?? false);
        if (embedded) continue;
        if (model.mesh.mode !== 'external-file' && !model.mesh.fileName) continue;
        const name = model.mesh.fileName ?? `${model.name}.stl`;
        const label = `Szene, Modell '${model.name}'`;
        if (wanted !== 'available') {
          this.stageSceneFile(folder, name, label);
        } else if (!isPlainFileName(name)) {
          this.missingMeshes.set(model.name, `'${name}' ist kein einfacher Dateiname im Ordner der Szene (nur solche werden gelesen)`);
        } else if (!existsSync(join(folder, name))) {
          this.missingMeshes.set(model.name, `'${name}' fehlt im Ordner der Szene`);
        } else {
          this.stageSceneFile(folder, name, label);
        }
      }
    }
    if (options.write) this.outputs.push({ staged, target: this.core.writePath(original, what) });
    return { staged, dir, original };
  }

  /** Copies `name` from the scene's folder next to the staged scene (once). */
  stageSceneFile(folder: string, name: string, what: string): string {
    if (!isPlainFileName(name)) {
      throw new ArgumentError(`${what}: Verweis '${name}' ist kein einfacher Dateiname im Ordner der Szene. Nur solche Verweise werden gelesen.`);
    }
    const destination = join(this.sceneFolder(), name);
    if (!existsSync(destination)) wrapPath(() => copyVerifiedInput(this.policy, join(folder, name), destination));
    return destination;
  }

  private sceneFolder(): string {
    if (!this.sceneDir) {
      this.sceneDir = join(this.dir, 'szene');
      mkdirSync(this.sceneDir);
    }
    return this.sceneDir;
  }

  /** Publishes every result the tool wrote; nothing when the job was cancelled. */
  publish(ctx: JobContext): void {
    if (ctx.cancelled) throw new Error('abgebrochen');
    // Scenes last, so a published scene never names a mesh that is not there yet.
    const ordered = [...this.outputs].sort((a, b) => Number(a.target.toLowerCase().endsWith('.voxl')) - Number(b.target.toLowerCase().endsWith('.voxl')));
    for (const { staged, target } of ordered) {
      if (existsSync(staged)) wrapPath(() => publishFile(this.policy, target, staged));
    }
  }

  /** Shows the caller's paths instead of the job folder's in a program's answer. */
  mapPaths<T>(value: T): T {
    let text = JSON.stringify(value);
    for (const { staged, target } of this.outputs) text = replaceAllPath(text, staged, target);
    if (this.sceneDir) text = replaceAllPath(text, this.sceneDir, '<Szenenordner>');
    text = replaceAllPath(text, this.dir, '<Auftragsordner>');
    return JSON.parse(text) as T;
  }

  cleanup(): void {
    rmSync(this.dir, { recursive: true, force: true });
  }
}

function replaceAllPath(json: string, from: string, to: string): string {
  const variants = new Set([from, from.replace(/\\/g, '/')]);
  let out = json;
  for (const v of variants) {
    const encoded = JSON.stringify(v).slice(1, -1);
    out = out.split(encoded).join(JSON.stringify(to).slice(1, -1));
  }
  return out;
}

/** Runs a tool body with a private job folder; publishes on success, always cleans up. */
async function withFiles<T>(core: HeadlessCore, ctx: JobContext, body: (files: JobFiles) => Promise<T>): Promise<T> {
  const files = new JobFiles(core);
  try {
    const result = await body(files);
    files.publish(ctx);
    return files.mapPaths(result);
  } finally {
    files.cleanup();
  }
}

function wrapPath<T>(fn: () => T): T {
  try {
    return fn();
  } catch (error) {
    throw new ArgumentError(error instanceof Error ? error.message : String(error));
  }
}

function toResult(snap: JobSnapshot): ToolResult {
  if (snap.status === 'fertig') return { ok: true, data: snap.ergebnis };
  if (snap.status === 'fehler' || snap.status === 'abgebrochen') {
    return { ok: false, error: snap.fehler ?? snap.status };
  }
  const rest: JobSnapshot = { ...snap };
  delete rest.ergebnis;
  return {
    ok: true,
    data: { ...rest, hinweis: 'Läuft noch. Mit auftrag_status und dieser auftrag_id nachfragen.' },
  };
}

// ------------------------------------------------------------------------------------------
// Tools
// ------------------------------------------------------------------------------------------

const OPEN_FACES = ['x_min', 'x_max', 'y_min', 'y_max', 'z_min', 'z_max'] as const;

/** One hole, as `modell_stanzen` and `modell_aushoehlen.hive_loecher` take it. */
const HOLE_SCHEMA: JsonSchema = S.obj({
  mitte_mm: S.vec3('Mittelpunkt in Modellkoordinaten (mm).'),
  mitte_norm: S.vec3('Mittelpunkt normiert in der Bbox (je Achse 0–1).'),
  radius_mm: S.num('Radius in mm.', { minimum: 0.05, maximum: 50 }),
  radius_y_mm: S.num('Optional: zweiter Radius für ovale Löcher.', { minimum: 0.05, maximum: 50 }),
  richtung: S.vec3('Richtung der Lochachse (Einheitsvektor), z. B. [0,0,1].'),
  tiefe_mm: S.num('Tiefe in mm.', { minimum: 0.05, maximum: 1000 }),
}, ['radius_mm']);

function buildTools(): ToolDefinition[] {
  return [
    {
      name: 'formate_auflisten',
      title: 'Dateiformate',
      description: 'Listet die Druckdatei-Formate, die der Slicer schreiben kann, mit seinen Standardwerten.',
      inputSchema: S.obj({}),
      long: false,
      handler: async (_args, ctx, core) => lastJson((await core.dragonfruitCli(ctx, ['slice', 'info'])).stdout),
    },
    {
      name: 'drucker_auflisten',
      title: 'Druckerprofile auflisten',
      description: 'Listet die mitgelieferten Druckerprofile (presetId, Name, Format, Auflösung). Optional nach Text filtern.',
      inputSchema: S.obj({ filter: S.str('Teil des Namens, Herstellers oder der presetId, z. B. "Saturn 4".') }),
      long: false,
      handler: async (args, _ctx, core) => {
        const filter = str(args, 'filter')?.toLowerCase();
        const entries = core.printers().entries
          .filter((e) => !filter || `${e.presetId} ${e.name} ${e.manufacturer ?? ''}`.toLowerCase().includes(filter))
          .map((e) => ({ presetId: e.presetId, name: e.name, manufacturer: e.manufacturer, outputFormat: e.outputFormat, resolution: e.resolution }));
        return { anzahl: entries.length, drucker: entries };
      },
    },
    {
      name: 'drucker_lesen',
      title: 'Druckerprofil lesen',
      description: 'Gibt ein Druckerprofil vollständig zurück (Bauraum, Auflösung, Format, Spiegelung).',
      inputSchema: S.obj({ drucker: S.str('presetId oder Name aus drucker_auflisten.') }, ['drucker']),
      long: false,
      handler: async (args, _ctx, core) => {
        const entry = core.findPrinter(str(args, 'drucker')!);
        return core.printers().raw.get(entry.presetId);
      },
    },
    {
      name: 'modell_pruefen',
      title: 'Modell prüfen',
      description: 'Prüft ein Modell (STL, OBJ, 3MF): Dreiecke, Löcher, falsche Orientierung, Selbstüberschneidungen, Volumen.',
      inputSchema: S.obj({ eingabe: S.str('Modelldatei im erlaubten Ordner.'), warten_s: WAIT_ARG }, ['eingabe']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const input = files.input(args.eingabe, 'eingabe');
        return lastJson((await core.meshRepair(ctx, files, ['analyze', input])).stdout);
      }),
    },
    {
      name: 'modell_reparieren',
      title: 'Modell reparieren',
      description: 'Repariert ein Modell (Nähte schließen, Löcher füllen, Orientierung) und schreibt es als binäre STL. Mit automatisch=true (Standard) darf die Reparatur das Netz neu aufbauen, wenn es örtlich nicht geht.',
      inputSchema: S.obj({
        eingabe: S.str('Modelldatei (STL, OBJ, 3MF).'),
        ausgabe: S.str('Ziel-STL im erlaubten Ordner.'),
        automatisch: S.bool('Automatischer Weg mit Neuaufbau als Rückfall (Standard true).'),
        warten_s: WAIT_ARG,
      }, ['eingabe', 'ausgabe']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const input = files.input(args.eingabe, 'eingabe');
        const output = files.output(args.ausgabe, 'ausgabe', ['.stl']);
        const cli = ['repair', input, opt('out-stl', output.staged), '--progress'];
        if (args.automatisch !== false) cli.push('--auto');
        const report = lastJson((await core.meshRepair(ctx, files, cli)).stdout);
        return { ausgabe: output.target, bericht: report };
      }),
    },
    {
      name: 'modell_aushoehlen',
      title: 'Modell aushöhlen',
      description:
        'Höhlt ein Modell aus wie die App (gleiche Optionen, gleicher Rechenweg). Werte in Welt-mm wie im Panel; die Umrechnung auf das Modell (Skalierung, Drehung) macht dieselbe Funktion wie die App. '
        + 'Modi: cavity (geschlossen), shell_open_face (offene Fläche, dann offene_flaeche angeben), infill. Eingabe: binäre STL oder .bin-Dreiecksliste. '
        + 'Hive unter breiten Decken (hive=true, standardmäßig aus, nur Modus cavity, Zelle 12 mm, Wände 0,8 mm wie in der App) rechnet das eigene AGPL-Programm raycraft-hive: braucht mehr Harz, '
        + 'es können winzige eingeschlossene Pixelstellen (bis 5 Pixel) bleiben, noch nicht im Druck erprobt. Löcher in ein Hive-Modell: hive_loecher (vom massiven Modell aus, wie das Nachstanzen der App), nicht modell_stanzen.',
      inputSchema: S.obj({
        eingabe: S.str('Binäre STL oder .bin-Dreiecksliste (f32, 9 Werte je Dreieck).'),
        ausgabe: S.str('Ziel-STL.'),
        ausgabe_liste: S.str('Optional: Ergebnis zusätzlich als .bin-Dreiecksliste (genau die Bytes, die die App zurückbekommt).'),
        modus: S.str('cavity, shell_open_face oder infill (Standard cavity).', { enum: ['cavity', 'shell_open_face', 'infill'] }),
        wandstaerke_mm: S.num('Wandstärke in mm (Standard 2,0).', { minimum: 0.2, maximum: 20 }),
        voxel_mm: S.num('Voxelgröße in mm (Standard 0,65).', { minimum: 0.05, maximum: 10 }),
        offene_flaeche: S.str('Bei shell_open_face: welche Seite offen bleibt.', { enum: OPEN_FACES }),
        fuellung: S.str('Bei infill: lattice oder pillar.', { enum: ['lattice', 'pillar'] }),
        zelle_mm: S.num('Bei infill: Zellgröße in mm (Standard 4,2426).', { minimum: 0.5, maximum: 50 }),
        steg_radius_mm: S.num('Bei infill: Stegradius in mm (Standard 0,35).', { minimum: 0.05, maximum: 5 }),
        rotation_grad: S.vec3('Drehung des Modells in der Szene, Grad [x,y,z] (Standard 0,0,0).'),
        skalierung: S.vec3('Skalierung des Modells in der Szene [x,y,z] (Standard 1,1,1).'),
        weg: S.str('staged (wie beim Slicen, Standard) oder session (wie „Anwenden“ im Panel).', { enum: ['staged', 'session'] }),
        optionen_json: S.str('Fortgeschritten: die vollständigen Aushöhl-Optionen der App als JSON-Text (ersetzt alle Einzelwerte). Unbekannte Felder werden abgelehnt; ein Feld hive nur zusammen mit hive=true.'),
        hive: S.bool('Hive unter breiten Decken (Standard false). Nur im Modus cavity und bei gleichmäßiger Skalierung; mit offener Fläche wird ohne Hive gerechnet (Meldung).'),
        hive_loecher: {
          type: 'array',
          description: 'Nur mit hive=true: Löcher, die zusammen mit dem Hive gestanzt werden (Freiräume im Gitter vor den Löchern), Angaben wie bei modell_stanzen.loecher.',
          minItems: 1,
          maxItems: 64,
          items: HOLE_SCHEMA,
        },
        warten_s: WAIT_ARG,
      }, ['eingabe', 'ausgabe']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const input = files.input(args.eingabe, 'eingabe');
        const output = files.output(args.ausgabe, 'ausgabe', ['.stl']);
        const soupOut = args.ausgabe_liste !== undefined ? files.output(args.ausgabe_liste, 'ausgabe_liste', ['.bin']) : undefined;
        const soup = readSoup(input);
        const hiveWanted = args.hive === true;
        if (args.hive_loecher !== undefined && !hiveWanted) {
          throw new ArgumentError('hive_loecher gibt es nur mit hive=true. Löcher ohne Hive: modell_stanzen.');
        }
        let optionsJson = str(args, 'optionen_json');
        if (optionsJson === undefined) {
          const mode = (str(args, 'modus') ?? 'cavity') as 'cavity' | 'shell_open_face' | 'infill';
          if (mode === 'shell_open_face' && !args.offene_flaeche) {
            throw new ArgumentError('modus shell_open_face braucht offene_flaeche (x_min … z_max).');
          }
          const scale = vec(args, 'skalierung') ?? [1, 1, 1];
          // The app leaves the hive out on an unevenly scaled model and says why; here the call is refused.
          if (hiveWanted && !hiveScaleIsUniform({ x: scale[0], y: scale[1], z: scale[2] })) {
            throw new ArgumentError(`Hive gesperrt: ${hiveUnevenScaleText(core.config.repoDir)}`);
          }
          optionsJson = JSON.stringify(hollowOptionsLikeApp(soup, args, hiveWanted));
        } else {
          let parsed: unknown;
          try {
            parsed = JSON.parse(optionsJson);
          } catch {
            throw new ArgumentError('optionen_json ist kein gültiges JSON.');
          }
          const hasHive = parsed !== null && typeof parsed === 'object' && (parsed as Record<string, unknown>).hive != null;
          if (hasHive && !hiveWanted) throw new ArgumentError('optionen_json enthält hive, Hive ist aber standardmäßig aus: zusätzlich hive=true angeben.');
          if (!hasHive && hiveWanted) throw new ArgumentError('hive=true, aber optionen_json hat kein Feld hive ({"cellMm", "wallMm"} in Modell-mm, wie die App es sendet).');
        }
        const inBin = join(files.dir, 'eingabe.bin');
        const optFile = join(files.dir, 'optionen.json');
        const outBin = soupOut?.staged ?? join(files.dir, 'ausgabe.bin');
        writeFileSync(inBin, soupBytes(soup));
        if (hiveWanted && args.hive_loecher !== undefined) {
          const withHoles = JSON.parse(optionsJson) as { hive: Record<string, unknown> };
          withHoles.hive.punches = { punches: punchesFromArgs(soup, args.hive_loecher as Array<Record<string, unknown>>) };
          optionsJson = JSON.stringify(withHoles);
        }
        writeFileSync(optFile, optionsJson);
        ctx.progress(`aushöhlen${hiveWanted ? ' mit Hive' : ''} (${soup.length / 9} Dreiecke)`);
        if (hiveWanted) {
          const result = await core.hive(ctx, files, [
            'hollow', '--input', inBin, '--options', optFile, '--way', str(args, 'weg') ?? 'staged',
            '--output', output.staged, '--output-soup', outBin,
          ]);
          const report = (result.hive ?? {}) as Record<string, unknown>;
          const status = typeof report.status === 'string' ? report.status : 'failed';
          // A refused punch is an error (raycraft-hive already answers it with ok=false); never "applied".
          if (status === 'punch_refused') {
            throw new Error(`Aushöhlen mit Hive fehlgeschlagen: ${hiveStatusText(core.config.repoDir, status)} (Meldecode punch_refused).`);
          }
          const ml = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? Math.round(v) / 1000 : undefined);
          delete result.outputs; // private job paths
          return {
            ausgabe: output.target,
            ...(soupOut ? { ausgabe_liste: soupOut.target } : {}),
            optionen: JSON.parse(optionsJson),
            ...result,
            hive: {
              ...report,
              angewendet: status === 'applied',
              gesperrt: status === 'blocked_open_face' || status === 'blocked_mode',
              // Resin of the result and the void left in it (ml), with or without hive.
              harz_ml: ml(report.resinMm3),
              hohlraum_rest_ml: ml(report.remainingVoidMm3),
              meldung: hiveStatusText(core.config.repoDir, status, report.filledShare) ?? 'Hive angewendet.',
              hinweis: hiveNotice(core.config.repoDir),
            },
          };
        }
        const result = lastJson((await core.meshRepair(ctx, files, [
          'hollow', inBin, opt('options', optFile), opt('path', str(args, 'weg') ?? 'staged'),
          opt('out-soup', outBin), opt('out-stl', output.staged),
        ])).stdout);
        return { ausgabe: output.target, ...(soupOut ? { ausgabe_liste: soupOut.target } : {}), optionen: JSON.parse(optionsJson), ...(result as object) };
      }),
    },
    {
      name: 'modell_stanzen',
      title: 'Löcher stanzen',
      description:
        'Stanzt zylindrische Löcher (z. B. Ablauflöcher) wie die App. Lage je Loch als mitte_mm (Modellkoordinaten in mm) oder mitte_norm (0–1 in der Modell-Bbox), dazu Radius, Richtung und Tiefe.',
      inputSchema: S.obj({
        eingabe: S.str('Binäre STL oder .bin-Dreiecksliste, meist das ausgehöhlte Modell.'),
        ausgabe: S.str('Ziel-STL.'),
        ausgabe_liste: S.str('Optional: Ergebnis zusätzlich als .bin-Dreiecksliste.'),
        loecher: {
          type: 'array',
          description: 'Die Löcher.',
          minItems: 1,
          maxItems: 64,
          items: HOLE_SCHEMA,
        },
        warten_s: WAIT_ARG,
      }, ['eingabe', 'ausgabe', 'loecher']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const input = files.input(args.eingabe, 'eingabe');
        const output = files.output(args.ausgabe, 'ausgabe', ['.stl']);
        const soupOut = args.ausgabe_liste !== undefined ? files.output(args.ausgabe_liste, 'ausgabe_liste', ['.bin']) : undefined;
        const soup = readSoup(input);
        const options = { punches: punchesFromArgs(soup, args.loecher as Array<Record<string, unknown>>) };
        const inBin = join(files.dir, 'eingabe.bin');
        const optFile = join(files.dir, 'optionen.json');
        const outBin = soupOut?.staged ?? join(files.dir, 'ausgabe.bin');
        writeFileSync(inBin, soupBytes(soup));
        writeFileSync(optFile, JSON.stringify(options));
        const result = lastJson((await core.meshRepair(ctx, files, [
          'punch', inBin, opt('options', optFile), opt('out-soup', outBin), opt('out-stl', output.staged),
        ])).stdout);
        return { ausgabe: output.target, ...(soupOut ? { ausgabe_liste: soupOut.target } : {}), optionen: options, ...(result as object) };
      }),
    },
    {
      name: 'szene_erstellen',
      title: 'Szene anlegen',
      description: 'Legt eine leere Szene (.voxl, das Format der App) an. Modelle für die Szene gehören in denselben Ordner.',
      inputSchema: S.obj({ szene: S.str('Pfad der neuen .voxl-Datei.') }, ['szene']),
      long: false,
      handler: async (args, ctx, core) => {
        const target = core.writePath(args.szene, 'szene');
        requireExt(target, ['.voxl'], 'szene');
        return core.withSceneLock(target, () => withFiles(core, ctx, async (files) => {
          const scene = files.output(target, 'szene', ['.voxl']);
          await core.tsCli(ctx, files, ['scene', 'create', opt('output', scene.staged), '--json']);
          return { szene: scene.target };
        }), ctx);
      },
    },
    {
      name: 'szene_modell_hinzufuegen',
      title: 'Modell in die Szene',
      description: 'Fügt ein STL-Modell der Szene hinzu (Position, Drehung in Grad, Skalierung). Die STL muss im Ordner der Szene liegen.',
      inputSchema: S.obj({
        szene: S.str('.voxl-Datei.'),
        modell: S.str('STL im selben Ordner wie die Szene.'),
        name: S.str('Anzeigename (Standard: Dateiname).'),
        position_mm: S.vec3('Position [x,y,z] in mm.'),
        rotation_grad: S.vec3('Drehung [x,y,z] in Grad.'),
        skalierung: S.vec3('Skalierung [x,y,z].'),
      }, ['szene', 'modell']),
      long: false,
      handler: async (args, ctx, core) => {
        const sceneReal = core.readPath(args.szene, 'szene');
        return core.withSceneLock(sceneReal, () => withFiles(core, ctx, async (files) => {
          const model = core.readPath(args.modell, 'modell');
          if (dirname(model).toLowerCase() !== dirname(sceneReal).toLowerCase()) {
            throw new ArgumentError('Die STL muss im selben Ordner wie die Szene liegen (die Szene speichert nur den Dateinamen).');
          }
          const scene = await files.scene(sceneReal, 'szene', { meshes: false, write: true });
          const stagedModel = files.stageSceneFile(dirname(sceneReal), basename(model), 'modell');
          const cli = ['scene', 'add-model', scene.staged, opt('mesh', stagedModel), '--json'];
          if (str(args, 'name') !== undefined) cli.push(opt('name', str(args, 'name')!));
          const p = vec(args, 'position_mm');
          if (p) cli.push(opt('position', p.join(',')));
          const r = vec(args, 'rotation_grad');
          if (r) cli.push(opt('rotate', r.map((d) => (d * Math.PI) / 180).join(',')));
          const s = vec(args, 'skalierung');
          if (s) cli.push(opt('scale', s.join(',')));
          return lastJson((await core.tsCli(ctx, files, cli)).stdout);
        }), ctx);
      },
    },
    {
      name: 'szene_anzeigen',
      title: 'Szene anzeigen',
      description: 'Listet die Modelle der Szene mit Kennung, Name und Lage.',
      inputSchema: S.obj({ szene: S.str('.voxl-Datei.') }, ['szene']),
      long: false,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const sceneReal = core.readPath(args.szene, 'szene');
        const scene = await core.withSceneLock(sceneReal, () => files.scene(sceneReal, 'szene', { meshes: false, write: false }), ctx);
        return lastJson((await core.tsCli(ctx, files, ['scene', 'list-models', scene.staged, '--json'])).stdout);
      }),
    },
    {
      name: 'szene_modell_aendern',
      title: 'Modell in der Szene ändern',
      description: 'Ändert ein Modell der Szene: verschieben/drehen/skalieren (transformieren), auf die Platte setzen, in XY mittig setzen oder entfernen.',
      inputSchema: S.obj({
        szene: S.str('.voxl-Datei.'),
        modell_id: S.str('Kennung aus szene_anzeigen.'),
        aktion: S.str('transformieren, auf_platte, mittig oder entfernen.', { enum: ['transformieren', 'auf_platte', 'mittig', 'entfernen'] }),
        position_mm: S.vec3('Bei transformieren: Position [x,y,z] in mm.'),
        rotation_grad: S.vec3('Bei transformieren: Drehung [x,y,z] in Grad.'),
        skalierung: S.vec3('Bei transformieren: Skalierung [x,y,z].'),
      }, ['szene', 'modell_id', 'aktion']),
      long: false,
      handler: async (args, ctx, core) => {
        const sceneReal = core.readPath(args.szene, 'szene');
        return core.withSceneLock(sceneReal, () => withFiles(core, ctx, async (files) => {
          const action = str(args, 'aktion');
          const sub = action === 'transformieren' ? 'transform-model' : action === 'auf_platte' ? 'place-on-platform' : action === 'mittig' ? 'center-xy' : 'remove-model';
          const needsMeshes = sub === 'place-on-platform' || sub === 'center-xy';
          // Placing or centring reads the one model's mesh, nothing else.
          const scene = await files.scene(sceneReal, 'szene', { meshes: needsMeshes ? { model: str(args, 'modell_id')! } : false, write: true });
          const cli = ['scene', sub, scene.staged, opt('id', str(args, 'modell_id')!), '--json'];
          if (needsMeshes) cli.push(opt('mesh-dir', scene.dir), '--mesh-dir-only');
          if (sub === 'transform-model') {
            const p = vec(args, 'position_mm');
            if (p) cli.push(opt('position', p.join(',')));
            const r = vec(args, 'rotation_grad');
            if (r) cli.push(opt('rotate', r.map((d) => (d * Math.PI) / 180).join(',')));
            const s = vec(args, 'skalierung');
            if (s) cli.push(opt('scale', s.join(',')));
          }
          const { stdout } = await core.tsCli(ctx, files, cli);
          return stdout.trim() ? lastJson(stdout) : { ok: true };
        }), ctx);
      },
    },
    {
      name: 'szene_anordnen',
      title: 'Szene anordnen',
      description: 'Ordnet alle Modelle auf der Platte an (gleicher Algorithmus wie die App).',
      inputSchema: S.obj({
        szene: S.str('.voxl-Datei.'),
        drucker: S.str('presetId, deren Bauraum gilt (sonst 218 × 122 mm).'),
        abstand_mm: S.num('Abstand zwischen Modellen (Standard 2).', { minimum: 0, maximum: 50 }),
        warten_s: WAIT_ARG,
      }, ['szene']),
      long: true,
      handler: async (args, ctx, core) => {
        const sceneReal = core.readPath(args.szene, 'szene');
        return core.withSceneLock(sceneReal, () => withFiles(core, ctx, async (files) => {
          const scene = await files.scene(sceneReal, 'szene', { meshes: true, write: true });
          const cli = ['scene', 'arrange', scene.staged, opt('mesh-dir', scene.dir), '--json'];
          if (num(args, 'abstand_mm') !== undefined) cli.push(opt('spacing', num(args, 'abstand_mm')!));
          if (str(args, 'drucker')) {
            const raw = core.printers().raw.get(core.findPrinter(str(args, 'drucker')!).presetId) as { buildVolumeMm?: { width?: number | null; depth?: number | null }; display?: { resolutionX?: number; resolutionY?: number }; pixelSize?: { x?: number; y?: number } };
            const width = raw.buildVolumeMm?.width ?? ((raw.display?.resolutionX ?? 0) * (raw.pixelSize?.x ?? 0)) / 1000;
            const depth = raw.buildVolumeMm?.depth ?? ((raw.display?.resolutionY ?? 0) * (raw.pixelSize?.y ?? 0)) / 1000;
            if (width > 0 && depth > 0) cli.push(opt('build-width-mm', width), opt('build-depth-mm', depth));
          }
          cli.push('--mesh-dir-only');
          return lastJson((await core.tsCli(ctx, files, cli)).stdout);
        }), ctx);
      },
    },
    {
      name: 'fusskalibrierung_erzeugen',
      title: 'Fuß-Kalibrierwürfel',
      description:
        'Erzeugt das Kalibriermodell für den Fußausgleich: 6 Würfel 10 × 10 × 5 mm mit erhabenen Ziffern 1–6, je Zone ein eigener Bodentoleranz-Wert (mm, negativ schrumpft). '
        + 'Die Werte stehen im Dateinamen; beim Slicen bekommt jede Zone ihren Wert wie in der App. Optional gleich in eine Szene setzen.',
      inputSchema: S.obj({
        ordner: S.str('Zielordner (bei Szene: deren Ordner).'),
        werte_mm: { type: 'array', description: '6 Werte in mm, Zone 1–6 (Standard 0, -0.05, -0.1, -0.15, -0.2, -0.25).', items: { type: 'number', minimum: -1, maximum: 1 }, minItems: 6, maxItems: 6 },
        szene: S.str('Optional: .voxl, in die das Modell gesetzt wird.'),
        position_mm: S.vec3('Optional: Position in der Szene [x,y,z].'),
      }, ['ordner']),
      long: false,
      handler: async (args, ctx, core) => {
        const folder = core.writeFolder(args.ordner, 'ordner');
        const sceneReal = args.szene !== undefined ? core.readPath(args.szene, 'szene') : undefined;
        if (sceneReal && dirname(sceneReal).toLowerCase() !== folder.toLowerCase()) {
          throw new ArgumentError('ordner muss der Ordner der Szene sein.');
        }
        const run = () => withFiles(core, ctx, async (files) => {
          const scene = sceneReal ? await files.scene(sceneReal, 'szene', { meshes: false, write: true }) : undefined;
          const outDir = scene?.dir ?? join(files.dir, 'kalibrierung');
          if (!scene) mkdirSync(outDir);
          const cli = ['calibration', 'foot-cubes', opt('output', outDir), '--json'];
          const values = args.werte_mm as number[] | undefined;
          if (values) cli.push(opt('values', values.join(',')));
          if (scene) cli.push(opt('scene', scene.staged));
          const p = vec(args, 'position_mm');
          if (p) cli.push(opt('position', p.join(',')));
          const result = lastJson((await core.tsCli(ctx, files, cli)).stdout) as { stl: string; [key: string]: unknown };
          // The file name comes from the calibration values; publish it like any result.
          const target = files.output(join(folder, basename(result.stl)), 'ordner', ['.stl']);
          writeFileSync(target.staged, readFileSync(result.stl));
          return { ...result, stl: target.target };
        });
        return sceneReal ? core.withSceneLock(sceneReal, run, ctx) : run();
      },
    },
    {
      name: 'slicen',
      title: 'Slicen',
      description:
        'Slict eine Szene zur Druckdatei (GOO, CTB, … je nach Drucker) mit demselben Job wie die App (`scene slice`). '
        + 'Fußausgleich: fussausgleich_durch (slicer/printer/none), fuss_verlauf (flat/linear), bodentoleranz_mm; Fuß-Kalibrierwürfel in der Szene bekommen ihre 6 Zonen. '
        + 'Sendet nichts an einen Drucker.',
      inputSchema: S.obj({
        szene: S.str('.voxl-Datei; die Modelle liegen in ihrem Ordner.'),
        ausgabe: S.str('Zieldatei, Endung passend zum Drucker (.goo, .ctb, …).'),
        drucker: S.str('presetId oder Name aus drucker_auflisten.'),
        drucker_datei: S.str('Alternativ: eigenes Druckerprofil oder App-Export (JSON).'),
        drucker_id: S.str('Bei drucker_datei mit mehreren Profilen: welches.'),
        material_datei: S.str('Optional: Materialprofil (JSON); sonst das Standardmaterial der App.'),
        platte: S.str('Platte (Kennung oder Nummer ab 1); Standard die aktive.'),
        schichthoehe_mm: S.num('Überschreibt die Schichthöhe.', { minimum: 0.005, maximum: 0.5 }),
        aa_preset: S.str('Kantenglättung wie im Panel (Standard balanced).', { enum: ['sharp', 'balanced', 'smooth', 'raw'] }),
        png_kompression: S.str('Leistungseinstellung der App (Standard auto).', { enum: ['auto', 'fastest', 'balanced', 'smallest', 'optimal'] }),
        aa_an_stuetzen: S.bool('Leistungseinstellung „AA an Stützen“ (Standard false).'),
        fussausgleich_durch: S.str('Wer den Elefantenfuß ausgleicht.', { enum: ['slicer', 'printer', 'none'] }),
        fuss_verlauf: S.str('Verlauf der Bodentoleranz über die Schichten.', { enum: ['flat', 'linear'] }),
        bodentoleranz_mm: S.num('Bodentoleranz des Materials in mm (negativ schrumpft).', { minimum: -1, maximum: 1 }),
        raft: S.str('Raft unter Stützen (Standard off).', { enum: ['off', 'solid', 'line'] }),
        job_ausgabe: S.str('Optional: Kopie des Slice-Jobs (JSON) zum Nachprüfen.'),
        warten_s: WAIT_ARG,
      }, ['szene', 'ausgabe']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        if (str(args, 'drucker') && str(args, 'drucker_datei')) throw new ArgumentError('Entweder drucker oder drucker_datei angeben, nicht beides.');
        const sceneReal = core.readPath(args.szene, 'szene');
        const output = files.output(args.ausgabe, 'ausgabe');
        const printerArgs: string[] = [];
        if (str(args, 'drucker')) {
          const printer = core.findPrinter(str(args, 'drucker')!);
          if (extname(output.target).toLowerCase() !== printer.outputFormat.toLowerCase()) {
            throw new ArgumentError(`ausgabe: ${printer.name} schreibt ${printer.outputFormat}, nicht ${extname(output.target) || 'ohne Endung'}.`);
          }
          printerArgs.push(opt('printer', printer.file), opt('printer-id', printer.presetId));
        } else if (str(args, 'drucker_datei')) {
          printerArgs.push(opt('printer', files.input(args.drucker_datei, 'drucker_datei')));
          if (str(args, 'drucker_id') !== undefined) printerArgs.push(opt('printer-id', str(args, 'drucker_id')!));
        } else {
          throw new ArgumentError('drucker oder drucker_datei fehlt (ohne Drucker gäbe es nur Rohwerte und keine GOO/CTB).');
        }
        // A consistent snapshot of the scene and its meshes; edits wait only while it is copied.
        // Hidden models and models on other plates may lack their file (see JobFiles.scene).
        const scene = await core.withSceneLock(sceneReal, () => files.scene(sceneReal, 'szene', { meshes: 'available', write: false }), ctx);
        const cli = ['scene', 'slice', scene.staged, opt('output', output.staged), opt('mesh-dir', scene.dir), '--json', ...printerArgs];
        if (str(args, 'material_datei')) cli.push(opt('material', files.input(args.material_datei, 'material_datei')));
        if (str(args, 'platte') !== undefined) cli.push(opt('plate', str(args, 'platte')!));
        if (num(args, 'schichthoehe_mm') !== undefined) cli.push(opt('layer-height', num(args, 'schichthoehe_mm')!));
        if (str(args, 'aa_preset')) cli.push(opt('aa-preset', str(args, 'aa_preset')!));
        if (str(args, 'png_kompression')) cli.push(opt('png-compression', str(args, 'png_kompression')!));
        if (typeof args.aa_an_stuetzen === 'boolean') cli.push(opt('aa-supports', args.aa_an_stuetzen ? 'on' : 'off'));
        if (str(args, 'fussausgleich_durch')) cli.push(opt('foot-by', str(args, 'fussausgleich_durch')!));
        if (str(args, 'fuss_verlauf')) cli.push(opt('foot-taper', str(args, 'fuss_verlauf')!));
        if (num(args, 'bodentoleranz_mm') !== undefined) cli.push(opt('bottom-tolerance-mm', num(args, 'bodentoleranz_mm')!));
        if (str(args, 'raft')) cli.push(opt('raft', str(args, 'raft')!));
        if (args.job_ausgabe !== undefined) cli.push(opt('job-out', files.output(args.job_ausgabe, 'job_ausgabe', ['.json']).staged));
        cli.push('--mesh-dir-only');
        const result = lastJson((await core.tsCli(ctx, files, cli)).stdout) as Record<string, unknown>;
        if (result.scene && typeof result.scene === 'object') (result.scene as Record<string, unknown>).voxl = sceneReal;
        return { ausgabe: output.target, ...result };
      }),
    },
    {
      name: 'ebene_pruefen',
      title: 'Schichten prüfen',
      description: 'Liest eine GOO-Datei ohne App: Kopfdaten und je gewählter Schicht belichtete Pixel, Fläche (mm²), Begrenzungsrahmen, Höhe; optional die Schicht als PNG. Andere Formate: noch nicht.',
      inputSchema: S.obj({
        datei: S.str('.goo-Datei.'),
        schichten: { type: 'array', description: 'Schichtnummern ab 0 (Standard: erste, mittlere, letzte).', items: { type: 'integer', minimum: 0 }, maxItems: 50 },
        png_ordner: S.str('Optional: Ordner für layer_<n>.png.'),
        warten_s: WAIT_ARG,
      }, ['datei']),
      long: true,
      handler: async (args, ctx, core) => withFiles(core, ctx, async (files) => {
        const checked = core.readPath(args.datei, 'datei');
        if (extname(checked).toLowerCase() !== '.goo') {
          throw new ArgumentError('ebene_pruefen liest bisher nur .goo. Für CTB z. B. UVtoolsCmd verwenden.');
        }
        const folder = args.png_ordner !== undefined ? core.writeFolder(args.png_ordner, 'png_ordner') : undefined;
        const { real: file, data: buf } = wrapPath(() => readVerified(core.config.policy, checked, MAX_GOO_BYTES));
        const goo = parseGoo(buf);
        const count = goo.layers.length;
        const wanted = (args.schichten as number[] | undefined) ?? [0, Math.floor(count / 2), count - 1];
        // Every index is checked before any layer is decoded; the PNGs are staged and published
        // together when all layers succeeded, so a bad index leaves no files behind.
        const bad = wanted.filter((index) => index >= count);
        if (bad.length > 0) throw new ArgumentError(`Schicht ${bad.join(', ')} gibt es nicht (0–${count - 1}).`);
        const header = Object.fromEntries(Object.entries(goo.header).filter(([k]) => !['Magic'].includes(k)));
        const pngs = new Map<number, { staged: string; target: string }>();
        const layers = [];
        for (const index of wanted) {
          if (ctx.cancelled) throw new Error('abgebrochen');
          ctx.progress(`Schicht ${index}`);
          const pixels = decodeGooLayer(buf, goo, index);
          const stats = layerStats(goo, index, pixels);
          let png = pngs.get(index);
          if (folder && !png) {
            png = files.output(join(folder, `layer_${index}.png`), 'png_ordner', ['.png']);
            writeFileSync(png.staged, encodeGreyPng(Number(goo.header.ResolutionX), Number(goo.header.ResolutionY), pixels));
            pngs.set(index, png);
          }
          layers.push({ ...stats, ...(png ? { png: png.target } : {}) });
        }
        return { datei: file, schichten_gesamt: count, kopf: header, schichten: layers };
      }),
    },
    {
      name: 'auftrag_status',
      title: 'Auftrag abfragen',
      description: 'Stand eines länger laufenden Auftrags; ist er fertig, steht das Ergebnis dabei. Optional kurz warten.',
      inputSchema: S.obj({ auftrag_id: S.str('Kennung aus der Antwort des Werkzeugs.'), warten_s: WAIT_ARG }, ['auftrag_id']),
      long: false,
      control: true,
      handler: async (args, _ctx, core) => core.jobs.wait(str(args, 'auftrag_id')!, num(args, 'warten_s') ?? 0),
    },
    {
      name: 'auftraege_auflisten',
      title: 'Aufträge auflisten',
      description: 'Alle Aufträge seit dem Start des Servers mit Status.',
      inputSchema: S.obj({}),
      long: false,
      control: true,
      handler: async (_args, _ctx, core) => ({ auftraege: core.jobs.list() }),
    },
    {
      name: 'auftrag_abbrechen',
      title: 'Auftrag abbrechen',
      description: 'Bricht einen wartenden oder laufenden Auftrag ab (mit allen Programmen, die er gestartet hat). Ergebnisdateien werden dann nicht geschrieben.',
      inputSchema: S.obj({ auftrag_id: S.str('Kennung des Auftrags.') }, ['auftrag_id']),
      long: false,
      control: true,
      handler: async (args, _ctx, core) => core.jobs.cancel(str(args, 'auftrag_id')!),
    },
  ];
}

/** Hollow options the way the app's Apply builds them (`buildApplyHollowOptions`). */
/** The app's Apply options for these panel values; `hiveEnabled` as the panel's hive switch. */
export function hollowOptionsLikeApp(soup: Float32Array, args: Record<string, unknown>, hiveEnabled = false) {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(soup, 3));
  const rot = vec(args, 'rotation_grad') ?? [0, 0, 0];
  const scl = vec(args, 'skalierung') ?? [1, 1, 1];
  const deg = Math.PI / 180;
  return buildApplyHollowOptions(
    {
      mode: (str(args, 'modus') ?? 'cavity') as 'cavity' | 'shell_open_face' | 'infill',
      voxelSizeMm: num(args, 'voxel_mm') ?? 0.65,
      shellThicknessMm: num(args, 'wandstaerke_mm') ?? 2.0,
      infillMode: (str(args, 'fuellung') ?? 'lattice') as 'lattice' | 'pillar',
      infillCellMm: num(args, 'zelle_mm') ?? 4.2426,
      infillBeamRadiusMm: num(args, 'steg_radius_mm') ?? 0.35,
      openFace: (str(args, 'offene_flaeche') ?? 'z_max') as (typeof OPEN_FACES)[number],
      hiveEnabled,
    },
    geometry,
    { scale: new THREE.Vector3(scl[0], scl[1], scl[2]), rotation: new THREE.Euler(rot[0] * deg, rot[1] * deg, rot[2] * deg) },
    [],
  );
}

/** Punch specs in the app's JSON (`centerNorm` in the source bbox, as `buildPunchOptionsFromPlacements`). */
export function punchesFromArgs(soup: Float32Array, holes: Array<Record<string, unknown>>) {
  const { min, max } = soupBounds(soup);
  return holes.map((hole, i) => {
    const mm = vec(hole, 'mitte_mm');
    const norm = vec(hole, 'mitte_norm');
    if ((mm ? 1 : 0) + (norm ? 1 : 0) !== 1) {
      throw new ArgumentError(`loecher[${i}]: genau eines von mitte_mm oder mitte_norm angeben.`);
    }
    const centerNorm = norm ?? (mm!.map((v, a) => {
      const span = max[a] - min[a];
      return span <= 1e-9 ? 0.5 : (v - min[a]) / span;
    }) as [number, number, number]);
    return {
      centerNorm,
      radiusMm: num(hole, 'radius_mm')!,
      ...(num(hole, 'radius_y_mm') !== undefined ? { radiusYMm: num(hole, 'radius_y_mm') } : {}),
      ...(vec(hole, 'richtung') ? { direction: vec(hole, 'richtung') } : {}),
      ...(num(hole, 'tiefe_mm') !== undefined ? { lengthMm: num(hole, 'tiefe_mm') } : {}),
    };
  });
}
