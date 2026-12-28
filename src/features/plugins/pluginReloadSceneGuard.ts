/**
 * Guards the open scene around a plugin import or removal (RayCraft beta.11).
 *
 * Both end in a webview reload, which drops the scene. Before anything changes,
 * unsaved work is written to the recovery autosave; the reload's startup check
 * then offers it again. Only a write that `flushAutosave` confirms counts as
 * secured, and only when the startup check will actually offer it.
 */

import { flushSceneAutosave, hasUnsavedSceneChanges } from '@/features/updater/updateBridge';
import { getSceneAutosaveSettingsSnapshot } from '@/components/settings/sceneAutosavePreferences';

export type PluginChangeSceneState =
  | { kind: 'clean' }
  | { kind: 'saved' }
  | { kind: 'unsaved'; reason: 'not-written' | 'recovery-prompt-off' | 'launched-with-file' };

export interface PluginChangeSceneDeps {
  /** The scene has changes not saved to its file. */
  hasUnsaved: () => boolean;
  /** `flushAutosave`: true only when this call wrote the autosave. */
  flush: () => Promise<boolean>;
  /** The startup check offers an autosave only while this setting is on. */
  recoveryPromptEnabled: () => boolean;
  /** Started with a scene file: the startup check skips recovery and opens the file again. */
  launchedWithSceneFile: () => Promise<boolean>;
}

/** Same probe as the startup check in `page.tsx`: a failed call counts as no file. */
async function launchedWithSceneFile(): Promise<boolean> {
  try {
    const { invoke } = await import('@tauri-apps/api/core');
    const files = await invoke<unknown[]>('get_launch_scene_files');
    return Array.isArray(files) && files.length > 0;
  } catch {
    return false;
  }
}

/** The app's own hooks (`window.__df_*` from `page.tsx`, autosave settings). */
export const defaultPluginChangeSceneDeps: PluginChangeSceneDeps = {
  hasUnsaved: () => hasUnsavedSceneChanges(),
  flush: () => flushSceneAutosave(),
  recoveryPromptEnabled: () => getSceneAutosaveSettingsSnapshot().recoveryPromptEnabled,
  launchedWithSceneFile,
};

/** Time the last write before the reload may take. The reload never waits longer. */
export const PLUGIN_RELOAD_FLUSH_TIMEOUT_MS = 8_000;

/**
 * `flush` waits for a write already in flight and then writes the current state
 * (forced run), so a tick that just finished or is still running never counts
 * as a failure. A write that does not finish within `timeoutMs` counts as not
 * secured: the user is asked instead of losing the scene silently.
 */
export async function secureSceneBeforePluginChange(
  deps: PluginChangeSceneDeps,
  timeoutMs: number = PLUGIN_RELOAD_FLUSH_TIMEOUT_MS,
): Promise<PluginChangeSceneState> {
  if (!deps.hasUnsaved()) return { kind: 'clean' };
  if (!deps.recoveryPromptEnabled()) return { kind: 'unsaved', reason: 'recovery-prompt-off' };
  if (await deps.launchedWithSceneFile()) return { kind: 'unsaved', reason: 'launched-with-file' };
  let written = false;
  try {
    written = (await settleWithin(deps.flush(), timeoutMs, false)) === true;
  } catch {
    written = false;
  }
  return written ? { kind: 'saved' } : { kind: 'unsaved', reason: 'not-written' };
}

/**
 * Whether to write the autosave once more right before the reload: the scene
 * changed after it was secured (or after a clean check) and is unsaved now. A
 * scene the user already agreed to lose is not written again.
 */
export function shouldFlushBeforeReload(
  state: PluginChangeSceneState | null,
  changedSinceCheck: boolean,
  hasUnsaved: boolean,
): boolean {
  if (state === null || state.kind === 'unsaved') return false;
  return changedSinceCheck && hasUnsaved;
}

/**
 * Right before the reload: write once more when `shouldFlushBeforeReload` says
 * so. `'warn'` when that write was needed and did not succeed (failed, threw or
 * timed out): the caller must not reload silently but ask first.
 */
export async function prepareReloadAfterPluginChange(
  state: PluginChangeSceneState | null,
  changedSinceCheck: boolean,
  deps: Pick<PluginChangeSceneDeps, 'hasUnsaved' | 'flush'>,
  timeoutMs: number = PLUGIN_RELOAD_FLUSH_TIMEOUT_MS,
): Promise<'reload' | 'warn'> {
  if (!shouldFlushBeforeReload(state, changedSinceCheck, deps.hasUnsaved())) return 'reload';
  let written = false;
  try {
    written = (await settleWithin(deps.flush(), timeoutMs, false)) === true;
  } catch {
    written = false;
  }
  return written ? 'reload' : 'warn';
}

/** Resolves with the promise's result, or `fallback` after `ms`; never rejects. */
export function settleWithin<T>(promise: Promise<T>, ms: number, fallback: T): Promise<T> {
  return new Promise<T>((resolve) => {
    const timer = setTimeout(() => resolve(fallback), ms);
    promise.then(
      (value) => { clearTimeout(timer); resolve(value); },
      () => { clearTimeout(timer); resolve(fallback); },
    );
  });
}
