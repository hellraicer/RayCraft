/**
 * A scene lock that holds across processes: an MCP server and the HTTP API (or two of either)
 * editing the same scene take turns. The lock is a small file beside the scene,
 * `.<scene>.raycraft-lock`, created exclusively (an existing file, link or folder of that name
 * makes the create fail, nothing is followed). It names its holder (process id, computer, a
 * random nonce) and is touched every few seconds while held.
 *
 * A lock is orphaned when its holder process is gone (same computer; a living holder is never
 * pushed out, however long its heartbeat stalls) or, for a holder on another computer, when it
 * was not touched for `STALE_MS`. A process id given to another process since is told by the
 * holder's start time (`started`), compared only once the lock was not renewed for `STALE_MS`.
 * An orphaned lock is
 * taken over by renaming it to a private name first and checking that the renamed file is the
 * one judged orphaned; a lock that was renewed in between is put back.
 */
import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  closeSync, linkSync, openSync, readFileSync, renameSync, statSync, unlinkSync, utimesSync, writeSync,
} from 'node:fs';
import { hostname } from 'node:os';
import { basename, dirname, join } from 'node:path';

/** A held lock is touched this often. */
const HEARTBEAT_MS = 2_000;
/** Not touched for this long: orphaned, whatever the process id says. */
export const STALE_MS = 30_000;
const POLL_MS = 100;
/** An unreadable lock file older than this is not being written any more. */
const UNREADABLE_GRACE_MS = 2_000;
/** How long a tool waits for a scene another process is editing. */
export const LOCK_WAIT_MS = 10 * 60 * 1000;

/** `started`: the holder process's start (ms since 1970), to tell a reused process id. */
type Holder = { pid: number; host: string; nonce: string; since: string; started?: number };
/** Start times of the same process, read twice, differ by less than this. */
const START_TOLERANCE_MS = 5_000;


export class SceneLockTimeoutError extends Error {}

export function lockPathFor(scenePath: string): string {
  return join(dirname(scenePath), `.${basename(scenePath)}.raycraft-lock`);
}

function readHolder(path: string): Holder | null {
  try {
    const parsed = JSON.parse(readFileSync(path, 'utf8')) as Partial<Holder>;
    if (typeof parsed.pid !== 'number' || typeof parsed.nonce !== 'string' || typeof parsed.host !== 'string') return null;
    return parsed as Holder;
  } catch {
    return null;
  }
}

/** This process's start, ms since 1970. */
function ownStart(): number {
  return Math.round(Date.now() - process.uptime() * 1000);
}

const startCache = new Map<number, { at: number; start: number | null }>();

/**
 * When process `pid` started (ms since 1970), or null when unknown. Windows: Windows PowerShell
 * with its own module path (one inherited from PowerShell 7 breaks its modules); elsewhere the
 * age of `/proc/<pid>`. Asked only for a lock not renewed for STALE_MS, cached for a while.
 */
export function processStart(pid: number): number | null {
  const cached = startCache.get(pid);
  if (cached && Date.now() - cached.at < STALE_MS) return cached.start;
  let start: number | null = null;
  try {
    if (process.platform === 'win32') {
      const env = { ...process.env };
      delete env.PSModulePath;
      const exe = join(process.env.SystemRoot ?? process.env.windir ?? 'C:\\Windows', 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
      const out = spawnSync(exe, ['-NoProfile', '-NonInteractive', '-Command',
        `[DateTimeOffset]::new((Get-Process -Id ${Math.trunc(pid)} -ErrorAction Stop).StartTime).ToUnixTimeMilliseconds()`],
      { encoding: 'utf8', windowsHide: true, env, timeout: 10_000 });
      const ms = Number((out.stdout ?? '').trim());
      if (out.status === 0 && Number.isFinite(ms) && ms > 0) start = ms;
    } else {
      start = statSync(`/proc/${Math.trunc(pid)}`).ctimeMs;
    }
  } catch {
    start = null;
  }
  startCache.set(pid, { at: Date.now(), start });
  return start;
}

function processAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM'; // exists, belongs to someone else
  }
}

/** Why a lock file counts as orphaned, or null while its holder is alive. */
function orphanReason(path: string, holder: Holder | null): string | null {
  let age: number;
  try {
    age = Date.now() - statSync(path).mtimeMs;
  } catch {
    return null; // gone: the next create will tell
  }
  if (holder === null) return age > UNREADABLE_GRACE_MS ? 'unlesbar' : null; // a holder may still be writing it
  // R8-6: on this computer the process decides. A living holder whose heartbeat stalled (event
  // loop busy for more than STALE_MS) keeps its lock; the waiter gives up after its wait instead.
  if (holder.host === hostname()) {
    if (holder.pid === process.pid) return null;
    if (!processAlive(holder.pid)) return `Prozess ${holder.pid} läuft nicht mehr`;
    // Alive, but not renewed: a different process may have got the id. Only a start time that
    // does not match pushes the lock out; an unknown one keeps it.
    if (age > STALE_MS && typeof holder.started === 'number') {
      const start = processStart(holder.pid);
      if (start !== null && Math.abs(start - holder.started) > START_TOLERANCE_MS) {
        return `Prozess-ID ${holder.pid} gehört jetzt einem anderen Prozess`;
      }
    }
    return null;
  }
  if (age > STALE_MS) return `seit ${Math.round(age / 1000)} s nicht erneuert`;
  return null;
}

function tryCreate(path: string, holder: Holder): boolean {
  let fd: number;
  try {
    fd = openSync(path, 'wx');
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'EEXIST' || (error as NodeJS.ErrnoException).code === 'EPERM') return false;
    throw error;
  }
  try {
    writeSync(fd, JSON.stringify(holder));
  } finally {
    closeSync(fd);
  }
  return true;
}

/** Takes an orphaned lock away; true when it was removed. */
function takeOver(path: string, judged: Holder | null): boolean {
  const aside = `${path}.${randomBytes(6).toString('hex')}.alt`;
  try {
    renameSync(path, aside);
  } catch {
    return false; // someone else was faster
  }
  const moved = readHolder(aside);
  if (judged !== null && moved?.nonce !== judged.nonce) {
    // Renewed in between: put it back unless a new lock already took the name.
    try {
      linkSync(aside, path);
    } catch {
      // the name is taken again; the renewed holder notices at release
    }
    try {
      unlinkSync(aside);
    } catch {
      // already gone
    }
    return false;
  }
  try {
    unlinkSync(aside);
  } catch {
    // already gone
  }
  return true;
}

/**
 * Waits for the scene's lock and returns its release. `cancelled` is polled; a cancelled wait
 * throws. Waits at most `waitMs`.
 */
export async function acquireSceneLock(
  scenePath: string,
  options: { cancelled?: () => boolean; waitMs?: number; onWait?: (message: string) => void } = {},
): Promise<() => void> {
  const path = lockPathFor(scenePath);
  const holder: Holder = {
    pid: process.pid, host: hostname(), nonce: randomBytes(12).toString('hex'), since: new Date().toISOString(), started: ownStart(),
  };
  const deadline = Date.now() + (options.waitMs ?? LOCK_WAIT_MS);
  let told = false;
  for (;;) {
    if (tryCreate(path, holder)) break;
    const other = readHolder(path);
    const reason = orphanReason(path, other);
    if (reason !== null && takeOver(path, other)) {
      process.stderr.write(`[raycraft] verwaiste Szenensperre entfernt (${reason}): ${path}\n`);
      continue;
    }
    if (options.cancelled?.()) throw new Error('abgebrochen');
    if (Date.now() > deadline) {
      throw new SceneLockTimeoutError(`Die Szene wird gerade von einem anderen Vorgang bearbeitet${other ? ` (Prozess ${other.pid})` : ''}; nach ${Math.round((options.waitMs ?? LOCK_WAIT_MS) / 1000)} s aufgegeben. Später erneut versuchen.`);
    }
    if (!told) {
      options.onWait?.('wartet auf die Szene (ein anderer Vorgang bearbeitet sie)');
      told = true;
    }
    await new Promise((r) => setTimeout(r, POLL_MS + Math.floor(Math.random() * POLL_MS)));
  }
  const heartbeat = setInterval(() => {
    try {
      const now = new Date();
      utimesSync(path, now, now);
    } catch {
      // released or taken over; release() sorts it out
    }
  }, HEARTBEAT_MS);
  heartbeat.unref();
  let released = false;
  return () => {
    if (released) return;
    released = true;
    clearInterval(heartbeat);
    // Remove only our own lock (it may have been taken over after a long stall).
    if (readHolder(path)?.nonce === holder.nonce) {
      try {
        unlinkSync(path);
      } catch {
        // already gone
      }
    }
  };
}
