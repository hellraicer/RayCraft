import { uploadMesh, type MeshRequest } from './meshReadUpload';
import type { BufferGeometry } from 'three';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

import {
  isSceneReadPlugin,
  type InstalledSideloadedPlugin,
  type PluginReadPermission,
} from './sideloadedPlugins';
import { SceneReadError, type SceneReadSnapshot } from './sceneReadSnapshot';

/**
 * "Analyze with plugin": the renderer half of `plugin_read_session.rs` and
 * `plugin_scene_bridge.rs` (command table in `2026-12-28_r19_s2_host.md`).
 *
 * Two parts. The scene bridge answers the host's `plugin-scene-request` events
 * with the snapshot from `sceneReadSnapshot.ts`, always and in time: every path,
 * a thrown error included, ends in exactly one `plugin_scene_answer`. The job
 * store runs one analysis at a time and keeps its state outside React, so the
 * card can come and go with the mode and the app stays usable meanwhile.
 */

export const SCENE_REQUEST_EVENT = 'dragonfruit://plugin-scene-request';
export const JOB_PROGRESS_EVENT = 'dragonfruit://plugin-job-progress';
export const JOB_RESULT_EVENT = 'dragonfruit://plugin-job-result';

export type SceneRequest = { requestId: string; jobId: string; want: 'scene' | 'fingerprint' };

/** The JSON text `plugin_scene_answer` takes for one request. Never throws. */
export function sceneAnswerPayload(want: SceneRequest['want'], build: () => SceneReadSnapshot): string {
  try {
    const { scene, fingerprint } = build();
    return JSON.stringify(want === 'fingerprint' ? { fingerprint } : { fingerprint, scene });
  } catch (error) {
    const code = error instanceof SceneReadError ? error.code : 'internal';
    const message = error instanceof Error && error.message ? error.message : 'the scene could not be read';
    return JSON.stringify({ error: { code, message: message.slice(0, 500) } });
  }
}

export type PluginJobHost = {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<() => void>;
};

export const tauriPluginJobHost: PluginJobHost = {
  invoke: (command, args) => invoke(command, args),
  listen: async (event, handler) => listen(event, (message) => handler(message.payload as never)),
};

/**
 * Answers the host's scene requests until the returned function is called.
 * `build` reads the live scene each time; it is called once per request.
 */
export async function startSceneReadBridge(
  build: () => SceneReadSnapshot,
  host: PluginJobHost = tauriPluginJobHost,
  geometryOf: (id: string) => BufferGeometry | undefined = () => undefined,
): Promise<() => void> {
  const active = new Map<string, AbortController>();
  const stopCancel = await host.listen<string>('dragonfruit://plugin-mesh-cancel', (job) => active.get(job)?.abort());
  const stop = await host.listen<SceneRequest | MeshRequest>(SCENE_REQUEST_EVENT, (request) => {
    if (!request || typeof request.requestId !== 'string') return;
    if (request.want === 'mesh') {
      const controller = new AbortController();
      active.set(request.jobId, controller);
      void uploadMesh(request, build, geometryOf, controller.signal, (payload) =>
        host.invoke<string>('plugin_scene_answer', { requestId: request.requestId, payload }))
        .catch((error) => console.warn('[plugin-job] mesh answer failed', error))
        .finally(() => { if (active.get(request.jobId) === controller) active.delete(request.jobId); });
      return;
    }
    const payload = sceneAnswerPayload(request.want === 'fingerprint' ? 'fingerprint' : 'scene', build);
    void host.invoke('plugin_scene_answer', { requestId: request.requestId, payload }).catch((error) => {
      console.warn('[plugin-job] scene answer failed', error);
    });
  }).catch((error) => { stopCancel(); throw error; });
  return () => {
    stop();
    stopCancel();
    for (const controller of active.values()) controller.abort();
  };
}

// ------------------------------------------------------------ job state ----

export type JobWarning = { code: string; message: string; modelId: string | null };

export type JobSummary = {
  status: 'ok' | 'partial' | 'failed';
  code: string | null;
  codeKnown: boolean;
  title: string;
  message: string;
  modelsTotal: number | null;
  modelsProcessed: number;
  warnings: JobWarning[];
  resultId: string | null;
};

export type JobResultEvent = {
  jobId: string;
  pluginId: string;
  outcome: 'done' | 'cancelled' | 'failed';
  summary?: JobSummary;
  sceneRevision: number | null;
  hostSessionId: string;
  stale: boolean | null;
  /** `code` only for limits of the actions contract (`result-too-large`, `too-many-blocks`). */
  failure?: { kind: string; message: string; code?: string };
  /** Actions contract v2 only: what became of the result blocks. */
  blocks?: { shown: number; hidden: number; invalid: number };
};

export type AnalysisPlugin = { meshes?: boolean; id: string; name: string; version?: string; disabledReason?: string };

export type RunningJob = {
  jobId: string;
  pluginId: string;
  pluginName: string;
  progress: { done: number; total: number } | null;
  cancelling: boolean;
  /** When RayCraft started it (ms since epoch); 
ull for a job picked up after a reload. */
  startedAt: number | null;
};

/** Why a start did not happen; shown next to the button. */
export type StartNotice =
  | { kind: 'permission'; pluginName: string }
  | { kind: 'notApplicable'; pluginName: string; reason?: string }
  | { kind: 'startFailed'; pluginName: string; detail: string };

/** A finished job, with the times RayCraft measured itself (never taken from the plugin). */
export type FinishedJob = JobResultEvent & { pluginName: string; startedAt: number | null; finishedAt: number };

/** What the user allowed the selected plugin to read, as the host reports it. */
export type AnalysisAccess = {
  pluginId: string;
  scene: boolean;
  /** 
ull when the plugin does not ask for meshes. */
  meshes: boolean | null;
  applicable: boolean;
};

export type PluginAnalysisState = {
  plugins: AnalysisPlugin[];
  pluginsLoaded: boolean;
  job: RunningJob | null;
  notice: StartNotice | null;
  result: FinishedJob | null;
  /** The plugin the AI Analysis workspace works with; `null` means the first in the list. */
  selectedPluginId: string | null;
  /** The workspace menu entry shown on the right; kept here so it survives a mode switch. */
  activeEntryId: string;
  /** Read permissions of the selected plugin; 
ull until the host answered. */
  access: AnalysisAccess | null;
};

export const DEFAULT_ANALYSIS_ENTRY = 'analyze';

const INITIAL_STATE: PluginAnalysisState = {
  plugins: [],
  pluginsLoaded: false,
  job: null,
  notice: null,
  result: null,
  selectedPluginId: null,
  activeEntryId: DEFAULT_ANALYSIS_ENTRY,
  access: null,
};

/** The plugin the workspace works with: the chosen one while it is installed, else the first. */
export function selectedAnalysisPlugin(state: PluginAnalysisState): AnalysisPlugin | null {
  return state.plugins.find((plugin) => plugin.id === state.selectedPluginId) ?? state.plugins[0] ?? null;
}

/** One store per app; tests make their own with a fake host. */
export class PluginAnalysisStore {
  private state: PluginAnalysisState = INITIAL_STATE;
  private readonly listeners = new Set<() => void>();
  private unlisten: Array<() => void> = [];

  constructor(
    private readonly host: PluginJobHost = tauriPluginJobHost,
    private readonly now: () => number = () => Date.now(),
  ) {}

  getState = (): PluginAnalysisState => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<PluginAnalysisState>): void {
    this.state = { ...this.state, ...patch };
    for (const listener of this.listeners) listener();
  }

  /** Listens for the host's job events and picks up a job still running. */
  async attach(): Promise<void> {
    if (this.unlisten.length > 0) return;
    this.unlisten.push(
      await this.host.listen<{ jobId: string; done: number; total: number }>(JOB_PROGRESS_EVENT, (event) => {
        const job = this.state.job;
        if (!job || event?.jobId !== job.jobId) return;
        this.set({ job: { ...job, progress: { done: Number(event.done) || 0, total: Number(event.total) || 0 } } });
      }),
      await this.host.listen<JobResultEvent>(JOB_RESULT_EVENT, (event) => this.finish(event)),
    );
    try {
      const active = await this.host.invoke<{ jobId: string; pluginId: string } | null>('plugin_job_active');
      if (active && !this.state.job) {
        this.set({
          job: { jobId: active.jobId, pluginId: active.pluginId, pluginName: this.nameOf(active.pluginId), progress: null, cancelling: false, startedAt: null },
        });
      }
    } catch {
      // No host (browser build): nothing can be running.
    }
  }

  detach(): void {
    for (const stop of this.unlisten) stop();
    this.unlisten = [];
  }

  private nameOf(pluginId: string): string {
    return this.state.plugins.find((plugin) => plugin.id === pluginId)?.name ?? pluginId;
  }

  async refreshPlugins(): Promise<void> {
    let installed: InstalledSideloadedPlugin[] = [];
    try {
      installed = await this.host.invoke<InstalledSideloadedPlugin[]>('sideloaded_plugin_list');
    } catch {
      installed = [];
    }
    const plugins = installed
      .filter((plugin) => isSceneReadPlugin(plugin))
      .map((plugin) => ({
        id: plugin.manifest.id,
        name: plugin.manifest.name,
        ...(typeof plugin.manifest.version === 'string' && plugin.manifest.version ? { version: plugin.manifest.version } : {}),
        ...(plugin.manifest.capabilities.includes('meshRead') ? { meshes: true } : {}),
        ...(plugin.disabledReason ? { disabledReason: plugin.disabledReason } : {}),
      }))
      .sort((left, right) => left.name.localeCompare(right.name));
    this.set({ plugins, pluginsLoaded: true });
    const selected = selectedAnalysisPlugin(this.state);
    if (selected) await this.refreshAccess(selected.id);
    else this.set({ access: null });
  }

  /** Reads the selected plugin's read permissions; leaves access empty when the host cannot say. */
  async refreshAccess(pluginId: string): Promise<void> {
    // A plugin the host blocks cannot read anything; do not ask the host about it.
    if (this.state.plugins.find((plugin) => plugin.id === pluginId)?.disabledReason) {
      if (selectedAnalysisPlugin(this.state)?.id === pluginId) {
        this.set({ access: { pluginId, scene: false, meshes: null, applicable: false } });
      }
      return;
    }
    try {
      const scene = await this.host.invoke<PluginReadPermission>('plugin_read_permission_get', { pluginId });
      let meshes: boolean | null = null;
      if (scene.capabilities.includes('meshRead')) {
        const mesh = await this.host.invoke<PluginReadPermission>('plugin_read_permission_get', { pluginId, capability: 'meshRead' });
        meshes = scene.granted && mesh.granted;
      }
      if (selectedAnalysisPlugin(this.state)?.id !== pluginId) return;
      this.set({ access: { pluginId, scene: scene.granted, meshes, applicable: scene.applicable } });
    } catch {
      if (selectedAnalysisPlugin(this.state)?.id === pluginId) this.set({ access: null });
    }
  }

  /** Starts a job, or says why it does not; never throws. */
  async start(pluginId: string): Promise<void> {
    if (this.state.job) return;
    const pluginName = this.nameOf(pluginId);
    const plugin = this.state.plugins.find((entry) => entry.id === pluginId);
    if (plugin?.disabledReason) {
      this.set({ notice: { kind: 'notApplicable', pluginName, reason: plugin.disabledReason } });
      return;
    }
    let permission: PluginReadPermission;
    try {
      permission = await this.host.invoke<PluginReadPermission>('plugin_read_permission_get', { pluginId });
    } catch (error) {
      this.set({ notice: { kind: 'startFailed', pluginName, detail: String(error) } });
      return;
    }
    if (!permission.applicable) {
      this.set({ notice: { kind: 'notApplicable', pluginName } });
      return;
    }
    if (!permission.granted) {
      this.set({ notice: { kind: 'permission', pluginName } });
      return;
    }
    // Reserve the slot before the await so a second click cannot start twice.
    this.set({ notice: null, result: null, job: { jobId: '', pluginId, pluginName, progress: null, cancelling: false, startedAt: this.now() } });
    try {
      const started = await this.host.invoke<{ jobId: string; hostSessionId: string }>('plugin_job_start', { pluginId });
      // Read afresh: the narrowing from the guard above no longer holds after the await.
      const job: RunningJob | null = this.getState().job;
      if (job && job.jobId === '' && job.pluginId === pluginId) {
        this.set({ job: { ...job, jobId: started.jobId } });
      }
      // The result may have come before this answer; `finish` then left it in `pending`.
      const early = this.pendingResults.get(started.jobId);
      if (early) {
        this.pendingResults.delete(started.jobId);
        this.finish(early);
      }
    } catch (error) {
      this.set({ job: null, notice: { kind: 'startFailed', pluginName, detail: String(error) } });
    }
  }

  async cancel(): Promise<void> {
    const job = this.state.job;
    if (!job || !job.jobId || job.cancelling) return;
    this.set({ job: { ...job, cancelling: true } });
    try {
      await this.host.invoke<boolean>('plugin_job_cancel', { jobId: job.jobId });
    } catch {
      // The result event still ends the job; the host stops it after 2 s at the latest.
    }
  }

  private readonly pendingResults = new Map<string, JobResultEvent>();

  private finish(event: JobResultEvent): void {
    if (!event || typeof event.jobId !== 'string') return;
    const job = this.state.job;
    if (job && job.jobId === '') {
      // `plugin_job_start` has not answered yet.
      this.pendingResults.set(event.jobId, event);
      return;
    }
    if (!job || job.jobId !== event.jobId) return;
    this.set({ job: null, result: { ...event, pluginName: job.pluginName, startedAt: job.startedAt, finishedAt: this.now() } });
  }

  dismissResult(): void {
    this.set({ result: null, notice: null });
  }

  /** Chooses the plugin; ignored while a job runs (the result belongs to the running one). */
  selectPlugin(pluginId: string): void {
    if (this.state.job || this.state.selectedPluginId === pluginId) return;
    this.set({ selectedPluginId: pluginId, notice: null, access: null });
    void this.refreshAccess(pluginId);
  }

  selectEntry(entryId: string): void {
    if (this.state.activeEntryId === entryId) return;
    this.set({ activeEntryId: entryId });
  }
}

export const pluginAnalysisStore = new PluginAnalysisStore();

// ------------------------------------------------------------ result view --

/** Codes RayCraft describes itself; any other is shown as a general failure. */
export type ResultKind =
  | { kind: 'ok' | 'partial' | 'failed'; summary: JobSummary; codeUnknown: boolean }
  | { kind: 'cancelled' }
  | { kind: 'hostFailure'; failureKind: string; message: string };

export function describeJobResult(result: JobResultEvent): ResultKind {
  if (result.outcome === 'cancelled') return { kind: 'cancelled' };
  if (result.outcome === 'failed' || !result.summary) {
    return {
      kind: 'hostFailure',
      failureKind: result.failure?.kind ?? 'protocol',
      message: result.failure?.message ?? '',
    };
  }
  const summary = result.summary;
  const status = summary.status === 'ok' || summary.status === 'partial' ? summary.status : 'failed';
  return { kind: status, summary, codeUnknown: status === 'failed' && summary.codeKnown === false };
}
