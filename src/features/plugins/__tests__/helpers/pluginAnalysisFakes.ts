import {
  type JobResultEvent,
  type PluginJobHost,
} from '../../pluginAnalysis';
import type { InstalledSideloadedPlugin } from '../../sideloadedPlugins';

/** A host that records calls and lets the test fire events. */
export function fakeHost(answers: Record<string, (args?: Record<string, unknown>) => unknown> = {}) {
  const calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
  const handlers = new Map<string, (payload: unknown) => void>();
  const host: PluginJobHost = {
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      calls.push({ command, args });
      const answer = answers[command];
      if (!answer) throw new Error(`unexpected ${command}`);
      return await answer(args) as T;
    },
    async listen<T>(event: string, handler: (payload: T) => void) {
      handlers.set(event, handler as (payload: unknown) => void);
      return () => handlers.delete(event);
    },
  };
  return { host, calls, fire: (event: string, payload: unknown) => handlers.get(event)?.(payload) };
}

export function readPlugin(id: string, extra: Partial<InstalledSideloadedPlugin> = {}): InstalledSideloadedPlugin {
  return {
    manifest: {
      formatVersion: 1,
      id,
      name: `Reader ${id}`,
      version: '1.0.0',
      vendor: { name: 'Vendor' },
      minAppVersion: '0.4.0',
      capabilities: ['sceneRead'],
      entry: { kind: 'process', proto: 3, transport: 'pipe' },
      publisher: { key: 'k' },
      payload: { sha256: 'x', bytes: 1 },
      formats: [],
      hostApi: 1,
    },
    publisherFingerprint: 'ab',
    importedAt: '2026-12-28T00:00:00Z',
    sealed: false,
    ...extra,
  };
}

export function jobResult(jobId: string, extra: Partial<JobResultEvent> = {}): JobResultEvent {
  return {
    jobId,
    pluginId: 'r.one',
    outcome: 'done',
    summary: {
      status: 'partial',
      code: null,
      codeKnown: true,
      title: '2 of 3 models checked',
      message: 'Text',
      modelsTotal: 3,
      modelsProcessed: 2,
      warnings: [{ code: 'geometry-unavailable', message: 'no meshes in beta.10', modelId: null }],
      resultId: null,
    },
    sceneRevision: 4,
    hostSessionId: 'hs',
    stale: false,
    ...extra,
  };
}

