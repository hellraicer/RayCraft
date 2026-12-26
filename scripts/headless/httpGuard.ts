/**
 * The HTTP API's gate: loopback only, a bearer token, and Host/Origin checks against DNS
 * rebinding and cross-site requests from a browser. Pure functions, so they are tested alone.
 */
import { spawnSync } from 'node:child_process';
import { createHash, randomBytes, timingSafeEqual } from 'node:crypto';
import {
  chmodSync, closeSync, existsSync, openSync, readFileSync, renameSync, statSync, unlinkSync, writeSync,
} from 'node:fs';
import { basename, dirname, join } from 'node:path';

export const LOOPBACK_HOST = '127.0.0.1';
const MIN_TOKEN_LENGTH = 32;

/** The Host header must name this server on the loopback address. */
export function isAllowedHost(hostHeader: string | undefined, port: number): boolean {
  if (!hostHeader) return false;
  const value = hostHeader.trim().toLowerCase();
  return value === `127.0.0.1:${port}` || value === `localhost:${port}`;
}

/**
 * A request without Origin (a script, curl) passes; a browser request passes only from this
 * server's own origin, which never serves pages, so in practice every browser request fails.
 */
export function isAllowedOrigin(originHeader: string | undefined, port: number): boolean {
  if (originHeader === undefined) return true;
  const value = originHeader.trim().toLowerCase();
  return value === `http://127.0.0.1:${port}` || value === `http://localhost:${port}`;
}

function digest(value: string): Buffer {
  return createHash('sha256').update(value, 'utf8').digest();
}

/** Compares `Authorization: Bearer <token>` in constant time. */
export function isValidBearer(authorizationHeader: string | undefined, token: string): boolean {
  if (!authorizationHeader) return false;
  const match = /^Bearer\s+(\S+)\s*$/i.exec(authorizationHeader);
  if (!match) return false;
  return timingSafeEqual(digest(match[1]), digest(token));
}

/**
 * The token: `RAYCRAFT_API_TOKEN` when set (at least 32 characters), else the token file,
 * created with a random token on first start. The file is written anew at every start with
 * rights for the current user alone and checked afterwards (`writeTokenFile`), so rights someone
 * else holds on an older file do not survive. The token itself is never logged; callers only
 * report the file it lives in.
 */
export function loadOrCreateToken(env: NodeJS.ProcessEnv, tokenFile: string): { token: string; source: string } {
  const fromEnv = env.RAYCRAFT_API_TOKEN;
  if (fromEnv !== undefined && fromEnv.length > 0) {
    if (fromEnv.length < MIN_TOKEN_LENGTH) {
      throw new Error(`RAYCRAFT_API_TOKEN ist zu kurz (mindestens ${MIN_TOKEN_LENGTH} Zeichen).`);
    }
    return { token: fromEnv, source: 'Umgebungsvariable RAYCRAFT_API_TOKEN' };
  }
  if (existsSync(tokenFile)) {
    const token = readFileSync(tokenFile, 'utf8').trim();
    if (token.length < MIN_TOKEN_LENGTH) {
      throw new Error(`Token-Datei ${tokenFile} enthält kein gültiges Token (mindestens ${MIN_TOKEN_LENGTH} Zeichen).`);
    }
    writeTokenFile(tokenFile, token); // replaces the file together with all its old rights
    return { token, source: `Datei ${tokenFile} (Zugriffsrechte neu gesetzt: nur der aktuelle Benutzer)` };
  }
  const token = randomBytes(32).toString('hex');
  writeTokenFile(tokenFile, token);
  return { token, source: `Datei ${tokenFile} (neu angelegt, nur für den aktuellen Benutzer lesbar)` };
}

/**
 * Writes the token file from scratch: a new empty file beside it (created exclusively), rights
 * for the current user only, then the token, a check of the rights, and a rename over the old
 * file, which takes the old file's rights away with it. The rights are checked again on the
 * final name; anything but the current user alone stops the start.
 */
function writeTokenFile(tokenFile: string, token: string): void {
  const temp = join(dirname(tokenFile), `.${basename(tokenFile)}.${randomBytes(6).toString('hex')}.neu`);
  let renamed = false;
  try {
    // Empty first, rights second, token third: the token is never in a file others may read.
    closeSync(openSync(temp, 'wx', 0o600));
    restrictToCurrentUser(temp);
    assertOnlyCurrentUser(temp);
    const fd = openSync(temp, 'r+');
    try {
      writeSync(fd, `${token}\n`);
    } finally {
      closeSync(fd);
    }
    renameSync(temp, tokenFile);
    renamed = true;
    assertOnlyCurrentUser(tokenFile);
  } finally {
    if (!renamed) {
      try {
        unlinkSync(temp);
      } catch {
        // nothing to remove
      }
    }
  }
}

/** A Windows system tool by full path (a `whoami` from Git or MSYS may come first on PATH). */
export function systemTool(name: string): string {
  return join(process.env.SystemRoot ?? process.env.windir ?? 'C:\\Windows', 'System32', `${name}.exe`);
}

/** The current Windows user (`whoami /user`): account name and SID (`S-1-5-21-…`). */
function currentUser(): { name: string; sid: string } {
  const out = spawnSync(systemTool('whoami'), ['/user', '/fo', 'csv', '/nh'], { encoding: 'utf8', windowsHide: true });
  const match = /"([^"]+)","(S-1-[0-9-]+)"/.exec(out.stdout ?? '');
  if (out.status !== 0 || !match) throw new Error('Windows-Benutzer (SID) ließ sich nicht ermitteln.');
  return { name: match[1], sid: match[2] };
}

/**
 * Leaves the file readable for the current user only: on Windows the inherited entries are
 * removed and full access is granted to this user's SID alone (no SYSTEM, no Administrators);
 * elsewhere mode 600.
 */
export function restrictToCurrentUser(file: string): void {
  if (process.platform !== 'win32') {
    chmodSync(file, 0o600);
    return;
  }
  const result = spawnSync(systemTool('icacls'), [file, '/inheritance:r', '/grant:r', `*${currentUser().sid}:(F)`], { encoding: 'utf8', windowsHide: true });
  if (result.status !== 0) {
    throw new Error(`Zugriffsrechte der Token-Datei ließen sich nicht setzen (icacls Code ${result.status}).`);
  }
}

/**
 * Stops unless the file is readable by the current user alone: on Windows exactly one access
 * entry, full access for this user, nothing inherited; elsewhere no rights for group or others.
 */
export function assertOnlyCurrentUser(file: string): void {
  if (process.platform !== 'win32') {
    if ((statSync(file).mode & 0o077) !== 0) throw new Error(`Token-Datei ${file} ist für andere lesbar (Modus nicht 600).`);
    return;
  }
  const entries = listAccessEntries(file);
  const { name } = currentUser();
  const own = entries.length === 1 && entries[0].toLowerCase().includes(`${name.toLowerCase()}:(f)`) && !entries[0].includes('(I)');
  if (!own) {
    throw new Error(`Zugriffsrechte der Token-Datei ${file} sind nicht „nur der aktuelle Benutzer“ (${entries.length} Einträge); Start abgebrochen.`);
  }
}

/**
 * The access entries of a file as `icacls` lists them (one per user or group), each as
 * `PRINCIPAL:(rights)`. icacls prints the file's path before the first entry and indents the
 * others by its length; the path is taken off, so a folder name such as `C:\Users\…` is never
 * read as an entry (R8-6: the token test failed with TEMP under C:\Users).
 */
export function listAccessEntries(file: string): string[] {
  const result = spawnSync(systemTool('icacls'), [file], { encoding: 'utf8', windowsHide: true });
  const lines = (result.stdout ?? '').split(/\r?\n/);
  const first = lines.findIndex((line) => line.trim().length > 0);
  if (first < 0) return [];
  const head = lines[first];
  // The path as icacls printed it: the given name, or else everything before the first entry.
  const pathLength = head.toLowerCase().startsWith(file.toLowerCase())
    ? file.length
    : head.length - head.trimStart().length + Math.max(0, head.trimStart().search(/ \S+:\(/));
  return lines
    .map((line, i) => (i === first ? line.slice(pathLength) : line).trim())
    .filter((line) => /^\S.*:\([A-Z]+\)/.test(line));
}

/** The API is off unless switched on explicitly. */
export function isApiEnabled(env: NodeJS.ProcessEnv): boolean {
  return env.RAYCRAFT_HEADLESS_API === '1';
}

export function parsePort(env: NodeJS.ProcessEnv): number {
  const raw = env.RAYCRAFT_API_PORT ?? '47615';
  const port = Number(raw);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) {
    throw new Error(`RAYCRAFT_API_PORT ungültig: ${raw} (1024–65535)`);
  }
  return port;
}
