/**
 * Jobs for the headless tools: every call runs as a job, one heavy job at a time, and a caller
 * that does not want to wait gets the job id back and asks later (`auftrag_status`). Child
 * processes start hidden (`windowsHide`), without a shell, and can be cancelled; a cancel ends
 * the child's whole process tree (the node CLI and the Rust slicer it started), and only that.
 * The queue is bounded: a full queue refuses new work instead of growing without end.
 */
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { join } from 'node:path';

export type JobState = 'wartet' | 'läuft' | 'fertig' | 'fehler' | 'abgebrochen';

export type JobContext = {
  /** Runs a program and resolves with its output; rejects on a non-zero exit. */
  run(command: string, args: readonly string[], options?: { cwd?: string; env?: NodeJS.ProcessEnv }): Promise<{ stdout: string; stderr: string }>;
  progress(message: string): void;
  readonly cancelled: boolean;
};

export type JobSnapshot = {
  auftrag_id: string;
  werkzeug: string;
  status: JobState;
  fortschritt: string;
  gestartet: string | null;
  beendet: string | null;
  sekunden: number;
  ergebnis?: unknown;
  fehler?: string;
};

type Job = {
  id: string;
  tool: string;
  queued: boolean;
  state: JobState;
  progress: string;
  queuedAt: number;
  startedAt: number | null;
  finishedAt: number | null;
  result?: unknown;
  error?: string;
  children: Set<ChildProcess>;
  cancelled: boolean;
  done: Promise<void>;
  listeners: Set<(message: string) => void>;
};

const MAX_KEPT_JOBS = 200;
const MAX_STDOUT_BYTES = 64 * 1024 * 1024;
/** Heavy jobs waiting behind the running one. */
export const MAX_WAITING_JOBS = 16;
/** Short jobs (scene edits, lists) running at the same time. */
export const MAX_RUNNING_SHORT_JOBS = 8;

/** The queue is full; the caller should try again later (HTTP 429). */
export class JobQueueFullError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'JobQueueFullError';
  }
}

const IS_WINDOWS = process.platform === 'win32';

/** Ends a child and everything it started; nothing else. */
function killTree(child: ChildProcess): void {
  if (child.pid === undefined || child.exitCode !== null) return;
  if (IS_WINDOWS) {
    // The pid is our own child's; /T takes its descendants with it.
    const taskkill = join(process.env.SystemRoot ?? process.env.windir ?? 'C:\\Windows', 'System32', 'taskkill.exe');
    const result = spawnSync(taskkill, ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' });
    if (result.status !== 0) child.kill();
    return;
  }
  try {
    process.kill(-child.pid, 'SIGKILL'); // the child leads its own process group (detached)
  } catch {
    child.kill('SIGKILL');
  }
}

export class JobManager {
  private readonly jobs = new Map<string, Job>();
  private queue: Promise<void> = Promise.resolve();

  constructor(private readonly baseEnv: NodeJS.ProcessEnv) {}

  /** `queued` jobs run one after another; the others start at once. */
  start(tool: string, work: (ctx: JobContext) => Promise<unknown>, options: { queued: boolean } = { queued: true }): string {
    const open = [...this.jobs.values()].filter((j) => j.queued === options.queued && (j.state === 'wartet' || j.state === 'läuft'));
    if (options.queued && open.filter((j) => j.state === 'wartet').length >= MAX_WAITING_JOBS) {
      throw new JobQueueFullError(`Warteschlange voll (${MAX_WAITING_JOBS} Aufträge warten). Später erneut versuchen oder einen Auftrag abbrechen.`);
    }
    if (!options.queued && open.length >= MAX_RUNNING_SHORT_JOBS) {
      throw new JobQueueFullError(`Zu viele gleichzeitige Aufrufe (${MAX_RUNNING_SHORT_JOBS}). Später erneut versuchen.`);
    }
    const id = randomUUID();
    const job: Job = {
      id,
      tool,
      queued: options.queued,
      state: 'wartet',
      progress: 'wartet auf einen freien Platz',
      queuedAt: Date.now(),
      startedAt: null,
      finishedAt: null,
      children: new Set(),
      cancelled: false,
      done: Promise.resolve(),
      listeners: new Set(),
    };
    const ctx = this.contextFor(job);
    const after = options.queued ? this.queue : Promise.resolve();
    job.done = after.then(async () => {
      if (job.cancelled) return;
      job.state = 'läuft';
      job.startedAt = Date.now();
      this.setProgress(job, 'läuft');
      try {
        job.result = await work(ctx);
        job.state = job.cancelled ? 'abgebrochen' : 'fertig';
      } catch (error) {
        job.state = job.cancelled ? 'abgebrochen' : 'fehler';
        job.error = error instanceof Error ? error.message : String(error);
      } finally {
        job.finishedAt = Date.now();
        this.setProgress(job, job.state);
      }
    });
    if (options.queued) this.queue = job.done.catch(() => undefined);
    this.jobs.set(id, job);
    this.prune();
    return id;
  }

  /** Waits up to `seconds` for the job, calling `onProgress` with each new progress line. */
  async wait(id: string, seconds: number, onProgress?: (message: string) => void, signal?: AbortSignal): Promise<JobSnapshot> {
    const job = this.require(id);
    if (onProgress) job.listeners.add(onProgress);
    try {
      let timer: NodeJS.Timeout | undefined;
      const timeout = new Promise<void>((resolveTimeout) => {
        timer = setTimeout(resolveTimeout, Math.max(0, seconds) * 1000);
      });
      const aborted = new Promise<void>((resolveAbort) => signal?.addEventListener('abort', () => resolveAbort(), { once: true }));
      await Promise.race([job.done, timeout, aborted]);
      if (timer) clearTimeout(timer);
    } finally {
      if (onProgress) job.listeners.delete(onProgress);
    }
    return this.snapshot(id);
  }

  snapshot(id: string): JobSnapshot {
    const job = this.require(id);
    const end = job.finishedAt ?? Date.now();
    const snapshot: JobSnapshot = {
      auftrag_id: job.id,
      werkzeug: job.tool,
      status: job.state,
      fortschritt: job.progress,
      gestartet: job.startedAt ? new Date(job.startedAt).toISOString() : null,
      beendet: job.finishedAt ? new Date(job.finishedAt).toISOString() : null,
      sekunden: job.startedAt ? Math.round((end - job.startedAt) / 100) / 10 : 0,
    };
    if (job.state === 'fertig') snapshot.ergebnis = job.result;
    if (job.error) snapshot.fehler = job.error;
    return snapshot;
  }

  list(): JobSnapshot[] {
    return [...this.jobs.keys()].map((id) => {
      const snapshot = this.snapshot(id);
      delete snapshot.ergebnis; // the list stays small; results come from auftrag_status
      return snapshot;
    });
  }

  cancel(id: string): JobSnapshot {
    const job = this.require(id);
    if (job.state === 'wartet' || job.state === 'läuft') {
      job.cancelled = true;
      for (const child of job.children) killTree(child);
      if (job.state === 'wartet') {
        job.state = 'abgebrochen';
        job.finishedAt = Date.now();
      }
    }
    return this.snapshot(id);
  }

  /** Stops every running child, for shutdown. */
  stopAll(): void {
    for (const job of this.jobs.values()) {
      if (job.state !== 'wartet' && job.state !== 'läuft') continue;
      job.cancelled = true;
      for (const child of job.children) killTree(child);
    }
  }

  private require(id: string): Job {
    const job = this.jobs.get(id);
    if (!job) throw new Error(`Auftrag '${id}' unbekannt (Aufträge leben nur, solange der Server läuft).`);
    return job;
  }

  private setProgress(job: Job, message: string): void {
    job.progress = message;
    for (const listener of job.listeners) listener(message);
  }

  private prune(): void {
    if (this.jobs.size <= MAX_KEPT_JOBS) return;
    for (const [id, job] of this.jobs) {
      if (this.jobs.size <= MAX_KEPT_JOBS) break;
      if (job.finishedAt) this.jobs.delete(id);
    }
  }

  private contextFor(job: Job): JobContext {
    return {
      get cancelled() {
        return job.cancelled;
      },
      progress: (message: string) => {
        this.setProgress(job, message);
      },
      run: (command, args, options = {}) => {
        if (job.cancelled) return Promise.reject(new Error('abgebrochen'));
        return new Promise((resolveRun, rejectRun) => {
          const child = spawn(command, [...args], {
            cwd: options.cwd,
            env: options.env ?? this.baseEnv,
            shell: false,
            windowsHide: true,
            // On POSIX the child leads a process group, so a cancel can end the group.
            detached: !IS_WINDOWS,
            stdio: ['ignore', 'pipe', 'pipe'],
          });
          job.children.add(child);
          const out: Buffer[] = [];
          let outBytes = 0;
          let errTail = '';
          child.stdout.on('data', (chunk: Buffer) => {
            outBytes += chunk.length;
            if (outBytes <= MAX_STDOUT_BYTES) out.push(chunk);
          });
          child.stderr.on('data', (chunk: Buffer) => {
            errTail = (errTail + chunk.toString('utf8')).slice(-16000);
            const lines = chunk.toString('utf8').split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
            if (lines.length > 0) this.setProgress(job, lines[lines.length - 1].slice(0, 300));
          });
          child.on('error', (error) => {
            job.children.delete(child);
            rejectRun(new Error(`${command} konnte nicht gestartet werden: ${error.message}`));
          });
          child.on('close', (code) => {
            job.children.delete(child);
            const stdout = Buffer.concat(out).toString('utf8');
            if (job.cancelled) {
              rejectRun(new Error('abgebrochen'));
            } else if (code === 0) {
              resolveRun({ stdout, stderr: errTail });
            } else {
              const lastLines = errTail.split(/\r?\n/).filter((l) => l.trim()).slice(-8).join('\n');
              // The program's own answer stays readable for callers that explain it (raycraft-hive).
              rejectRun(Object.assign(new Error(`Programm endete mit Code ${code}:\n${lastLines || stdout.slice(-2000)}`), { stdout: stdout.slice(-64 * 1024) }));
            }
          });
        });
      },
    };
  }
}
