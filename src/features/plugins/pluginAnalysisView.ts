import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';

import { describeJobResult, type AnalysisAccess, type AnalysisPlugin, type JobWarning, type PluginAnalysisState } from './pluginAnalysis';

/*
 * What the AI Analysis workspace shows, derived from the job store. Pure: no
 * React, no host. Texts for codes the read contract defines live here, in
 * RayCraft's catalog; anything else is the plugin's own text and is shown as such.
 */

export type WorkspaceStatus = 'ready' | 'running' | 'done' | 'partial' | 'failed' | 'cancelled' | 'stale';
export type Tone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info';

export const STATUS_TONE: Record<WorkspaceStatus, Tone> = {
  ready: 'neutral',
  running: 'accent',
  done: 'success',
  partial: 'warning',
  failed: 'danger',
  cancelled: 'neutral',
  stale: 'warning',
};

export const STATUS_WORD: Record<WorkspaceStatus, MessageDescriptor> = {
  ready: msg({ message: 'Ready', context: 'AI Analysis status' }),
  running: msg({ message: 'Running', context: 'AI Analysis status' }),
  done: msg({ message: 'Done', context: 'AI Analysis status' }),
  partial: msg({ message: 'Partial', context: 'AI Analysis status' }),
  failed: msg({ message: 'Error', context: 'AI Analysis status' }),
  cancelled: msg({ message: 'Cancelled', context: 'AI Analysis status' }),
  stale: msg({ message: 'Out of date', context: 'AI Analysis status' }),
};

/** One status for the whole workspace: what the status card, the menu badge and the header dot show. */
export function workspaceStatus(state: PluginAnalysisState): WorkspaceStatus {
  if (state.job) return 'running';
  const result = state.result;
  if (!result) return 'ready';
  const view = describeJobResult(result);
  if (view.kind === 'cancelled') return 'cancelled';
  if (view.kind === 'hostFailure' || view.kind === 'failed') return 'failed';
  if (result.stale === true) return 'stale';
  return view.kind === 'partial' ? 'partial' : 'done';
}

/** Measured by RayCraft between start and result; `null` when the start was not seen. */
export function jobDurationMs(state: PluginAnalysisState): number | null {
  const result = state.result;
  if (!result || result.startedAt === null) return null;
  return Math.max(0, result.finishedAt - result.startedAt);
}

/** Progress in percent, only when the plugin reported a total. */
export function progressPercent(progress: { done: number; total: number } | null): number | null {
  if (!progress || progress.total <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((progress.done / progress.total) * 100)));
}

export type IssueAction = 'openAccess' | 'reanalyze';
export type IssueSeverity = 'info' | 'warning' | 'danger';

/** A warning as the workspace shows it. `known` texts are RayCraft's; otherwise the plugin's message is shown. */
export type IssueView = {
  code: string;
  modelId: string | null;
  severity: IssueSeverity;
  known: boolean;
  title: MessageDescriptor | null;
  text: MessageDescriptor | null;
  pluginText: string;
  action: IssueAction | null;
  /** Shown instead of an action when the plugin package cannot do what would help. */
  limitation: MessageDescriptor | null;
};

type KnownCode = { severity: IssueSeverity; title: MessageDescriptor; text: MessageDescriptor; action?: IssueAction };

const KNOWN_WARNINGS: Record<string, KnownCode> = {
  'geometry-unavailable': {
    severity: 'warning',
    title: msg`Model shapes not shared`,
    text: msg`The plugin only saw the scene description, not the shapes of the models. Checks that need the geometry are missing.`,
    action: 'openAccess',
  },
  'geometry-reduced': {
    severity: 'info',
    title: msg`Model was simplified`,
    text: msg`RayCraft loaded this very large model with fewer triangles. The plugin checked the simplified mesh, the same one that is sliced.`,
  },
  'unbaked-modifiers': {
    severity: 'info',
    title: msg`Hollowing not included`,
    text: msg`Hollowing is only added at export, so the plugin checked the model without its cavity.`,
  },
  'unknown-plate': {
    severity: 'warning',
    title: msg`Build plate not found`,
    text: msg`The plugin asked for a build plate that is not in the scene.`,
  },
  'unknown-model': {
    severity: 'warning',
    title: msg`Model not found`,
    text: msg`The plugin asked for a model that is no longer in the scene.`,
  },
  'mesh-too-large': {
    severity: 'warning',
    title: msg`Model too large to share`,
    text: msg`This model is larger than RayCraft hands to plugins, so it was skipped.`,
  },
  'not-permitted': {
    severity: 'warning',
    title: msg`Access not allowed`,
    text: msg`RayCraft did not share this data because the permission is off.`,
    action: 'openAccess',
  },
  'geometry-pending': {
    severity: 'warning',
    title: msg`Model still loading`,
    text: msg`The model was still being imported while the plugin read the scene.`,
    action: 'reanalyze',
  },
  'stale-revision': {
    severity: 'warning',
    title: msg`Scene changed during the analysis`,
    text: msg`The scene changed while the plugin was reading it.`,
    action: 'reanalyze',
  },
};

const MESHES_NOT_OFFERED = msg`This plugin package cannot read model shapes. A newer package of the plugin would be needed.`;
const MESHES_ALREADY_ALLOWED = msg`Access to model shapes is already on. Analyze again to include them.`;

export function describeIssue(warning: JobWarning, plugin: AnalysisPlugin | null, access: AnalysisAccess | null): IssueView {
  const known = KNOWN_WARNINGS[warning.code];
  const base = { code: warning.code, modelId: warning.modelId, pluginText: warning.message };
  if (!known) {
    return { ...base, severity: 'warning', known: false, title: null, text: null, action: null, limitation: null };
  }
  let action: IssueAction | null = known.action ?? null;
  let limitation: MessageDescriptor | null = null;
  if (warning.code === 'geometry-unavailable') {
    if (!plugin?.meshes) {
      action = null;
      limitation = MESHES_NOT_OFFERED;
    } else if (access?.meshes === true) {
      action = 'reanalyze';
      limitation = MESHES_ALREADY_ALLOWED;
    }
  }
  return { ...base, severity: known.severity, known: true, title: known.title, text: known.text, action, limitation };
}

/** Why a job failed, in RayCraft's words where the contract names the code. */
const FAILURE_CODES: Record<string, MessageDescriptor> = {
  'no-models': msg`There were no models to check.`,
  'unsupported-scope': msg`The plugin cannot check this selection.`,
  'analysis-failed': msg`The plugin could not finish the analysis.`,
  'not-permitted': msg`RayCraft did not share the scene because the permission is off.`,
  'no-scene': msg`There was no scene to read.`,
  'geometry-pending': msg`A model was still loading. Analyze again when it has loaded.`,
  // Actions contract v2.
  'unknown-action': msg`The plugin does not know this action. It may need an update.`,
  'invalid-options': msg`The plugin did not accept the options. Check the values and start again.`,
  'no-history': msg`The plugin has no saved data for this yet.`,
  'unsupported-option': msg`The plugin cannot use one of the chosen options.`,
};

export function describeFailureCode(code: string | null): MessageDescriptor | null {
  return code ? FAILURE_CODES[code] ?? null : null;
}

export type AccessLevel = 'sceneAndModels' | 'sceneOnly' | 'off';

export function accessLevel(access: AnalysisAccess | null): AccessLevel | null {
  if (!access) return null;
  if (!access.scene) return 'off';
  return access.meshes ? 'sceneAndModels' : 'sceneOnly';
}

export const ACCESS_WORD: Record<AccessLevel, MessageDescriptor> = {
  sceneAndModels: msg({ message: 'Scene and models', context: 'AI Analysis access level' }),
  sceneOnly: msg({ message: 'Scene only', context: 'AI Analysis access level' }),
  off: msg({ message: 'Off', context: 'AI Analysis access level' }),
};
