/**
 * Where the headless servers find their programs and keep their data.
 *
 * - **Repo** (`node --import tsx scripts/headless/…`): programs from the repo's `target/release`
 *   folders, the TypeScript CLI through tsx, printer presets from `plugins/`. The allowed folders
 *   must be named (`RAYCRAFT_HEADLESS_ROOTS`), as before.
 * - **Installed** (the bundled `headless/raycraft-headless.mjs` shipped with the app): everything
 *   beside the bundle (`bin/`, `printers/`, `node/`), nothing from a repo. Data lives in RayCraft's
 *   data folder (`%APPDATA%\io.github.hellraicer.raycraft\headless`, in portable mode
 *   `<portable root>\data\headless`) unless set otherwise: `RAYCRAFT_HEADLESS_DATA` moves the whole
 *   folder, `RAYCRAFT_HEADLESS_ROOTS` / `RAYCRAFT_HEADLESS_TMP` / `RAYCRAFT_API_TOKEN_FILE` single
 *   parts. Without `RAYCRAFT_HEADLESS_ROOTS` the allowed folder is `<data>\arbeit` (created).
 */
import { existsSync, mkdirSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

declare const __RAYCRAFT_HEADLESS_BUNDLE__: boolean | undefined;

/** process.env or a plain object (tests). */
export type Env = Readonly<Record<string, string | undefined>>;

/** App identifier (`tauri.conf.json`); the data folder carries this name. */
export const APP_IDENTIFIER = 'io.github.hellraicer.raycraft';
/** File name of the bundle inside `<install>\headless\`. */
export const BUNDLE_FILE = 'raycraft-headless.mjs';

export type HeadlessLayout = {
  kind: 'repo' | 'installed';
  /** Repo root, or the `headless` folder of the installation. */
  home: string;
  meshRepairExe: string;
  hiveExe: string;
  dragonfruitCliExe: string;
  printersDir: string;
  /** How the TypeScript CLI is started (program, leading arguments, working folder). */
  tsCli: { args: string[]; cwd: string };
  /** Data folder (installed only). */
  dataDir: string | null;
  /** Allowed folders, `;`-separated text as in `RAYCRAFT_HEADLESS_ROOTS`. */
  roots: string[];
  tempRoot: string;
  tokenFile: string;
};

export function isBundled(): boolean {
  return typeof __RAYCRAFT_HEADLESS_BUNDLE__ !== 'undefined' && __RAYCRAFT_HEADLESS_BUNDLE__ === true;
}

function splitRoots(raw: string | undefined): string[] {
  return (raw ?? '').split(';').filter((r) => r.trim().length > 0);
}

function nonEmpty(value: string | undefined): string | undefined {
  return value && value.trim().length > 0 ? value : undefined;
}

/**
 * RayCraft's data folder for the headless part of an installation in `installDir` (the folder of
 * RayCraft.exe). Follows the app's portable rules (`DRAGONFRUIT_DATA_DIR`, marker file `portable`).
 */
export function installedDataDir(env: Env, installDir: string): string {
  const own = nonEmpty(env.RAYCRAFT_HEADLESS_DATA);
  if (own) return resolve(own);
  const portableEnv = nonEmpty(env.DRAGONFRUIT_DATA_DIR);
  if (portableEnv) return join(resolve(portableEnv), 'data', 'headless');
  if (existsSync(join(installDir, 'portable'))) return join(installDir, 'data', 'data', 'headless');
  const appData = nonEmpty(env.APPDATA) ?? join(homedir(), 'AppData', 'Roaming');
  return join(appData, APP_IDENTIFIER, 'headless');
}

/**
 * The program at `<dir>/<new name>`, or at the pre-rename `<dir>/<old name>` when only that
 * exists (an installation or build from before the rename). The new name wins when both do.
 */
function programPath(dir: string[], newName: string, oldName: string): string {
  const next = join(...dir, newName);
  if (existsSync(next)) return next;
  const old = join(...dir, oldName);
  return existsSync(old) ? old : next;
}

export function headlessLayout(env: Env, moduleUrl: string = import.meta.url): HeadlessLayout {
  const exe = process.platform === 'win32' ? '.exe' : '';
  if (isBundled()) {
    // The bundle is one file directly in `<install>\headless\`.
    const home = dirname(fileURLToPath(moduleUrl));
    const dataDir = installedDataDir(env, dirname(home));
    const roots = splitRoots(env.RAYCRAFT_HEADLESS_ROOTS);
    if (roots.length === 0) {
      const work = join(dataDir, 'arbeit');
      mkdirSync(work, { recursive: true });
      roots.push(work);
    }
    return {
      kind: 'installed',
      home,
      meshRepairExe: nonEmpty(env.RAYCRAFT_MESH_REPAIR_EXE) ? resolve(env.RAYCRAFT_MESH_REPAIR_EXE!) : programPath([home, 'bin'], `raycraft-mesh-repair${exe}`, `dragonfruit-mesh-repair${exe}`),
      hiveExe: nonEmpty(env.RAYCRAFT_HIVE_EXE) ? resolve(env.RAYCRAFT_HIVE_EXE!) : join(home, 'bin', `raycraft-hive${exe}`),
      dragonfruitCliExe: nonEmpty(env.DRAGONFRUIT_CLI_PATH) ? resolve(env.DRAGONFRUIT_CLI_PATH!) : programPath([home, 'bin'], `raycraft-cli${exe}`, `dragonfruit-cli${exe}`),
      printersDir: join(home, 'printers'),
      tsCli: { args: [join(home, BUNDLE_FILE), 'cli'], cwd: home },
      dataDir,
      roots,
      tempRoot: resolve(nonEmpty(env.RAYCRAFT_HEADLESS_TMP) ?? join(dataDir, 'tmp')),
      tokenFile: resolve(nonEmpty(env.RAYCRAFT_API_TOKEN_FILE) ?? join(dataDir, 'api-token')),
    };
  }
  const home = resolve(dirname(fileURLToPath(moduleUrl)), '..', '..');
  return {
    kind: 'repo',
    home,
    meshRepairExe: nonEmpty(env.RAYCRAFT_MESH_REPAIR_EXE)
      ? resolve(env.RAYCRAFT_MESH_REPAIR_EXE!)
      : programPath([home, 'rust', 'dragonfruit-mesh-repair', 'target', 'release'], `raycraft-mesh-repair${exe}`, `dragonfruit-mesh-repair${exe}`),
    hiveExe: nonEmpty(env.RAYCRAFT_HIVE_EXE)
      ? resolve(env.RAYCRAFT_HIVE_EXE!)
      : join(home, 'rust', 'dragonfruit-hive-infill', 'target', 'release', `raycraft-hive${exe}`),
    dragonfruitCliExe: nonEmpty(env.DRAGONFRUIT_CLI_PATH)
      ? resolve(env.DRAGONFRUIT_CLI_PATH!)
      : programPath([home, 'rust', 'dragonfruit-cli', 'target', 'release'], `raycraft-cli${exe}`, `dragonfruit-cli${exe}`),
    printersDir: join(home, 'plugins'),
    tsCli: { args: ['--import', 'tsx', join(home, 'scripts', 'dragonfruit-ts-cli.ts')], cwd: home },
    dataDir: null,
    roots: splitRoots(env.RAYCRAFT_HEADLESS_ROOTS),
    tempRoot: resolve(nonEmpty(env.RAYCRAFT_HEADLESS_TMP) ?? join(tmpdir(), 'raycraft-headless')),
    tokenFile: resolve(env.RAYCRAFT_API_TOKEN_FILE ?? join(homedir(), '.raycraft', 'headless-api-token')),
  };
}
