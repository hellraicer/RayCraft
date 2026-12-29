"use client";

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { I18n, MessageDescriptor } from '@lingui/core';
import { Trans } from '@lingui/react/macro';
import {
  Activity,
  AlertOctagon,
  AlertTriangle,
  Ban,
  Box,
  Brain,
  CheckCircle2,
  Circle,
  CircleDot,
  Clock,
  Copy,
  Crosshair,
  Cylinder,
  FileStack,
  FileText,
  GitFork,
  History,
  Info,
  Layers,
  LayoutGrid,
  Lightbulb,
  Loader2,
  Lock,
  MessageSquareQuote,
  MessageSquareText,
  Play,
  Rotate3d,
  RotateCcw,
  ScanSearch,
  Settings,
  ShieldCheck,
  Sparkles,
  Stethoscope,
  TrendingUp,
  Wrench,
  type LucideIcon,
} from 'lucide-react';
import { Button, Card, CardHeader, ProgressBar } from '@/components/atoms';
import { describeSideloadError } from '@/components/settings/SideloadedPluginDialogs';
import { PluginReadPermissionControl } from '@/components/settings/PluginReadPermissionControl';
import { openSettingsModal } from '@/components/settings/settingsModalEvents';
import {
  describeJobResult,
  pluginAnalysisStore,
  selectedAnalysisPlugin,
  DEFAULT_ANALYSIS_ENTRY,
  type AnalysisPlugin,
  type FinishedJob,
  type PluginAnalysisState,
  type PluginAnalysisStore,
  type StartNotice,
} from '@/features/plugins/pluginAnalysis';
import {
  ACCESS_WORD,
  STATUS_TONE,
  STATUS_WORD,
  accessLevel,
  describeFailureCode,
  describeIssue,
  jobDurationMs,
  progressPercent,
  workspaceStatus,
  type IssueView,
  type Tone,
  type WorkspaceStatus,
} from '@/features/plugins/pluginAnalysisView';
import {
  ACTION_ENTRY_PREFIX,
  actionAvailability,
  actionEntryId,
  menuSections,
  pickText,
  type MenuAction,
  type MenuSection,
  type StartRefusal,
} from '@/features/plugins/pluginActions';
import { Badge, FactList, IssueCard, MetricTile, Section, StatusCard, StatusDot, wrapText } from './pluginAnalysis/AnalysisBlocks';
import { ActionForm } from './pluginAnalysis/ActionForm';
import { ResultBlocks } from './pluginAnalysis/ResultBlocks';

/*
 * The AI Analysis workspace: the plugin's menu on the left, the chosen entry's
 * status, options and result on the right, the 3D view in between.
 *
 * Everything a plugin writes (title, message, warning texts) is rendered as
 * plain text nodes and labelled as the plugin's: no markup, no links. Codes the
 * read contract defines get RayCraft's own words. All state lives in the job
 * store, so leaving the mode keeps the job, the result and the chosen entry.
 *
 * Interpolating messages stay at module scope: React Compiler can rename locals
 * inside a component out from under the catalog id.
 */

const runningMessage = (pluginName: string) => msg`${pluginName} is reading the scene…`;
const progressMessage = (done: number, total: number) => msg`Step ${done} of ${total}`;
const progressPercentMessage = (done: number, total: number, percent: number) => msg`Step ${done} of ${total} · ${percent} %`;
const permissionMessage = (pluginName: string) =>
  msg`${pluginName} may not read the scene yet. Turn on “May read the scene” under Access, then try again.`;
const notApplicableMessage = (pluginName: string) =>
  msg`${pluginName} cannot read the scene with this RayCraft version.`;
const startFailedMessage = (pluginName: string, detail: string) =>
  msg`${pluginName} could not be started: ${detail}`;
const readyMessage = (pluginName: string) =>
  msg`${pluginName} checks the models in the scene and reports problems before you print. Nothing in the scene is changed.`;
const reportFromMessage = (pluginName: string) => msg`Report from ${pluginName}`;
const unknownCodeMessage = (code: string) =>
  msg`The plugin reported an error RayCraft does not know (${code}). Its own description follows.`;
const versionMessage = (version: string) => msg`Version ${version}`;
const atTimeMessage = (time: string) => msg`at ${time}`;
const modelsOfMessage = (processed: number, total: number) => msg`${processed} of ${total}`;
const secondsMessage = (seconds: string) => msg`${seconds} s`;
const minutesMessage = (minutes: number, seconds: number) => msg`${minutes} min ${seconds} s`;
const moreWarningsMessage = (count: number) => msg`Show ${count} more`;
const doneWarningsMessage = (count: number) => msg`The plugin checked the scene and reported ${count} warnings.`;
const doneWarningsScenelessMessage = (count: number) => msg`The plugin finished the action and reported ${count} warnings.`;
const pluginSaysMessage = (pluginName: string) => msg`From ${pluginName}:`;
const actionRunningMessage = (pluginName: string, action: string) => msg`${pluginName} is working on “${action}”…`;
const refusedMessage = (pluginName: string) => msg`RayCraft did not start ${pluginName}:`;
const lockedDetailMessage = (detail: string) => msg`Reason given by RayCraft: ${detail}`;

const STATUS_ICON: Record<WorkspaceStatus, LucideIcon> = {
  ready: Circle,
  running: Loader2,
  done: CheckCircle2,
  partial: AlertTriangle,
  failed: AlertOctagon,
  cancelled: Ban,
  stale: Clock,
};

const STATUS_SENTENCE: Partial<Record<WorkspaceStatus, MessageDescriptor>> = {
  done: msg`The plugin checked the scene and reported no problems.`,
  partial: msg`Part of the scene could not be checked. The warnings below say why.`,
  cancelled: msg`The analysis was cancelled.`,
  stale: msg`The scene has changed since this result. Analyze again for a current one.`,
};

/** For actions without a scene (scope `none`): nothing was checked in the scene. */
const STATUS_SENTENCE_SCENELESS: Partial<Record<WorkspaceStatus, MessageDescriptor>> = {
  done: msg`The plugin finished the action.`,
  partial: msg`The plugin finished only part of the action. The warnings below say why.`,
  cancelled: msg`The action was cancelled.`,
};

const HOST_FAILURE_MESSAGES: Record<string, MessageDescriptor> = {
  refused: msg`RayCraft did not start the plugin.`,
  start: msg`The plugin could not be started.`,
  crash: msg`The plugin ended unexpectedly.`,
  timeout: msg`The plugin did not answer in time and was stopped.`,
  notReading: msg`The plugin stopped reading RayCraft's messages and was stopped.`,
  protocol: msg`The plugin did not follow the protocol and was stopped.`,
};
const HOST_FAILURE_FALLBACK = msg`The analysis failed.`;
/** Host limits of the actions contract (`failure.code`). */
const HOST_FAILURE_CODES: Record<string, MessageDescriptor> = {
  'result-too-large': msg`The plugin sent more result data than RayCraft accepts and was stopped.`,
  'too-many-blocks': msg`The plugin sent more result parts than RayCraft accepts and was stopped.`,
};
/** Why the host refused an action start (contract §6), in RayCraft's words. */
const REFUSAL_MESSAGES: Record<StartRefusal, MessageDescriptor> = {
  'invalid-options': msg`The options do not fit what the plugin declares. Check them and start again.`,
  'unknown-action': msg`The plugin's menu no longer has this action. Reopen the AI Analysis.`,
  'actions-manifest-invalid': msg`The plugin's menu is faulty, so RayCraft cannot start its actions.`,
  'invalid-attachment': msg`RayCraft could not attach the print settings.`,
  'invalid-request': msg`RayCraft could not prepare this range for the plugin.`,
  locked: msg`This action needs a newer RayCraft version.`,
  busy: msg`Another job is still running. Wait until it has finished.`,
  blocked: msg`RayCraft does not run this plugin at the moment.`,
  'not-installed': msg`The plugin is no longer installed.`,
  other: msg`The plugin could not be started.`,
};
type LockReason = 'locked' | 'permissionScene' | 'permissionMeshes' | 'noModels' | 'blocked';
const LOCK_MESSAGES: Record<LockReason, MessageDescriptor> = {
  locked: msg`Needs a newer RayCraft version.`,
  permissionScene: msg`Needs permission to read the scene (Access).`,
  permissionMeshes: msg`Needs permission to read the model shapes (Access).`,
  noModels: msg`Add a model to the scene first.`,
  blocked: msg`RayCraft does not run this plugin at the moment.`,
};
const ACTION_READY = msg`Set the options and start. RayCraft only shows the result; nothing in the scene is changed.`;
const ACTION_READY_SCENELESS = msg`This action works with the plugin's own data, not with the scene.`;
const PLUGIN_LABEL = msg`Plugin`;
const WORKSPACE_TITLE = msg({ message: 'AI Analysis', comment: 'Title of the plugin menu panel in the AI Analysis workspace; same as the top bar step.' });
const MENU_LABEL = msg`Plugin menu`;
const MODELS_LABEL = msg`Models checked`;
const MODELS_SHORT_LABEL = msg`Models`;
const WARNINGS_LABEL = msg`Warnings`;
const DURATION_LABEL = msg`Duration`;
const PROGRESS_LABEL = msg`Analysis progress`;
const DETAILS_LABEL = msg`Technical details`;
const PRIVACY_LABEL = msg`What the plugin receives`;
const SHOW_FEWER = msg`Show fewer`;
const ACCESS_STATUS_WORD = msg`Access`;

const ISSUE_TONE: Record<IssueView['severity'], Tone> = { info: 'info', warning: 'warning', danger: 'danger' };
const ISSUE_ICON: Record<IssueView['severity'], LucideIcon> = { info: Info, warning: AlertTriangle, danger: AlertOctagon };
const VISIBLE_WARNINGS = 4;

/**
 * One entry of the left menu. RayCraft's own entries carry catalog messages;
 * entries a plugin declares later (step 3, manifest menu) carry its plain text.
 */
export type AnalysisMenuEntry = {
  id: string;
  label: MessageDescriptor | string;
  description: MessageDescriptor | string;
  icon: LucideIcon;
  /** Set for entries of the plugin's menu (actions contract v2). */
  action?: MenuAction;
};

/** Contract §2.2 symbols on RayCraft's own icons; unknown = `dot`. */
const ACTION_ICON: Record<string, LucideIcon> = {
  dot: Circle,
  cube: Box,
  orient: Rotate3d,
  support: GitFork,
  hole: CircleDot,
  hollow: Cylinder,
  layers: Layers,
  variants: Copy,
  plate: LayoutGrid,
  history: History,
  feedback: MessageSquareText,
  forecast: TrendingUp,
  diagnose: Stethoscope,
  model: Brain,
  recommend: Lightbulb,
  drift: Activity,
  calibrate: Crosshair,
  template: FileStack,
  repair: Wrench,
  warning: AlertTriangle,
  settings: Settings,
};

/** RayCraft's own entries: only what works today. */
const BUILTIN_ENTRIES: readonly AnalysisMenuEntry[] = [
  {
    id: DEFAULT_ANALYSIS_ENTRY,
    label: msg({ message: 'Analysis', context: 'AI Analysis menu entry' }),
    description: msg({ message: 'Check the scene', context: 'AI Analysis menu entry subline' }),
    icon: ScanSearch,
  },
  {
    id: 'access',
    label: msg({ message: 'Access', context: 'AI Analysis menu entry: read permissions' }),
    description: msg({ message: 'What the plugin may read', context: 'AI Analysis menu entry subline' }),
    icon: ShieldCheck,
  },
];

/**
 * The workspace menu. Step 3 (menu from the plugin manifest) appends the selected
 * plugin's declared entries here; the panels render whatever this returns.
 */
export function analysisMenuEntries(state?: PluginAnalysisState): AnalysisMenuEntry[] {
  const sections = state ? actionSections(state) : null;
  if (!sections) return [...BUILTIN_ENTRIES];
  const entries: AnalysisMenuEntry[] = sections.flatMap((section) => section.actions.map((action) => ({
    id: actionEntryId(action.id),
    label: pickText(action.title, 'en'),
    description: action.subtitle ? pickText(action.subtitle, 'en') : '',
    icon: ACTION_ICON[action.icon] ?? Circle,
    action,
  })));
  return [...entries, BUILTIN_ENTRIES[1]];
}

/**
 * The selected plugin's menu in display order, or `null` for the v1 entries:
 * a v1 package, a broken menu (`actions-manifest-invalid`), no answer yet or
 * a menu without one visible action.
 */
function actionSections(state: PluginAnalysisState): MenuSection[] | null {
  const plugin = selectedAnalysisPlugin(state);
  const menu = state.menu;
  if (!plugin || !menu || menu.pluginId !== plugin.id || menu.view?.state !== 'ok' || !menu.view.menu) return null;
  const sections = menuSections(menu.view.menu);
  return sections.length > 0 ? sections : null;
}

/** Why an action cannot start now, or `null`. */
function actionLock(action: MenuAction, state: PluginAnalysisState, plugin: AnalysisPlugin | null): LockReason | null {
  if (plugin?.disabledReason) return 'blocked';
  const rights = { sceneRead: state.access ? state.access.scene : true, meshRead: state.access ? state.access.meshes === true : true };
  const availability = actionAvailability(action, rights, state.scene.hasModels);
  if (availability.startable) return null;
  if (availability.reason === 'locked') return 'locked';
  if (availability.reason === 'no-models') return 'noModels';
  return action.requires.includes('sceneRead') && !rights.sceneRead ? 'permissionScene' : 'permissionMeshes';
}

/** The job and result of one action only (the store keeps the last of any). */
function stateOfAction(state: PluginAnalysisState, actionId: string): PluginAnalysisState {
  return {
    ...state,
    job: state.job?.actionId === actionId ? state.job : null,
    result: state.result?.actionId === actionId ? state.result : null,
  };
}

function activeEntry(entries: AnalysisMenuEntry[], state: PluginAnalysisState): AnalysisMenuEntry {
  return entries.find((entry) => entry.id === state.activeEntryId) ?? entries[0];
}

type Translate = (descriptor: MessageDescriptor) => string;

function text(value: MessageDescriptor | string, translate: Translate): string {
  return typeof value === 'string' ? value : translate(value);
}

function entryLabel(entry: AnalysisMenuEntry, translate: Translate, locale: string): string {
  return entry.action ? pickText(entry.action.title, locale) : text(entry.label, translate);
}

function useAnalysisState(store: PluginAnalysisStore): PluginAnalysisState {
  return React.useSyncExternalStore(store.subscribe, store.getState, store.getState);
}

function clockTime(i18n: I18n, at: number): string {
  return i18n.date(new Date(at), { hour: '2-digit', minute: '2-digit' });
}

function formatDuration(i18n: I18n, translate: Translate, ms: number): string {
  if (ms < 60_000) {
    const seconds = ms / 1000;
    return translate(secondsMessage(i18n.number(seconds, { maximumFractionDigits: seconds < 10 ? 1 : 0 })));
  }
  const total = Math.round(ms / 1000);
  return translate(minutesMessage(Math.floor(total / 60), total % 60));
}

function noticeLines(notice: StartNotice, translate: Translate): string[] {
  if (notice.kind === 'permission') return [translate(permissionMessage(notice.pluginName))];
  if (notice.kind === 'notApplicable') {
    const lines = [translate(notApplicableMessage(notice.pluginName))];
    if (notice.reason) {
      const readable = describeSideloadError(notice.reason);
      lines.push(readable ? translate(readable) : notice.reason);
    }
    return lines;
  }
  if (notice.kind === 'refused') {
    const lines = [`${translate(refusedMessage(notice.pluginName))} ${translate(REFUSAL_MESSAGES[notice.code])}`];
    if (notice.detail) lines.push(translate(lockedDetailMessage(notice.detail)));
    return lines;
  }
  return [translate(startFailedMessage(notice.pluginName, notice.detail))];
}

/** The sentence under the status word. */
function statusSentence(status: WorkspaceStatus, state: PluginAnalysisState, plugin: AnalysisPlugin | null, translate: Translate, sceneless = false): string {
  const result = state.result;
  if (status === 'ready') return translate(readyMessage(plugin?.name ?? translate(PLUGIN_LABEL)));
  if (status === 'running') return translate(runningMessage(state.job?.pluginName ?? ''));
  if (status === 'failed' && result) {
    const view = describeJobResult(result);
    if (view.kind === 'hostFailure') {
      const limit = result.failure?.code ? HOST_FAILURE_CODES[result.failure.code] : undefined;
      return translate(limit ?? HOST_FAILURE_MESSAGES[view.failureKind] ?? HOST_FAILURE_FALLBACK);
    }
    if (view.kind === 'failed') {
      const known = describeFailureCode(view.summary.code);
      if (known) return translate(known);
      if (view.codeUnknown && view.summary.code) return translate(unknownCodeMessage(view.summary.code));
      return translate(HOST_FAILURE_FALLBACK);
    }
  }
  if (status === 'done' && result?.summary && result.summary.warnings.length > 0) {
    const count = result.summary.warnings.length;
    return translate(sceneless ? doneWarningsScenelessMessage(count) : doneWarningsMessage(count));
  }
  const sentence = (sceneless ? STATUS_SENTENCE_SCENELESS[status] : undefined) ?? STATUS_SENTENCE[status];
  return sentence ? translate(sentence) : '';
}

// ------------------------------------------------------------------- left ----

function entryBadge(entryId: string, state: PluginAnalysisState, translate: Translate): React.ReactNode {
  if (entryId.startsWith(ACTION_ENTRY_PREFIX)) {
    const own = stateOfAction(state, entryId.slice(ACTION_ENTRY_PREFIX.length));
    if (!own.job && !own.result) return null;
    const status = workspaceStatus(own);
    return <Badge tone={STATUS_TONE[status]} testId={`plugin-analysis-badge-${entryId}`}>{translate(STATUS_WORD[status])}</Badge>;
  }
  if (entryId === DEFAULT_ANALYSIS_ENTRY) {
    const status = workspaceStatus(state);
    if (status === 'ready') return null;
    const warnings = state.result?.summary?.warnings.length ?? 0;
    if ((status === 'partial' || status === 'done') && warnings > 0) {
      return <Badge tone="warning" testId="plugin-analysis-badge-analyze">{warnings}</Badge>;
    }
    return <Badge tone={STATUS_TONE[status]} testId="plugin-analysis-badge-analyze">{translate(STATUS_WORD[status])}</Badge>;
  }
  if (entryId === 'access') {
    const level = accessLevel(state.access);
    if (!level) return null;
    const tone: Tone = level === 'sceneAndModels' ? 'success' : level === 'sceneOnly' ? 'info' : 'neutral';
    return <Badge tone={tone} testId="plugin-analysis-badge-access">{translate(ACCESS_WORD[level])}</Badge>;
  }
  return null;
}

function MenuEntryButton({ entry, selected, state, plugin, store }: {
  entry: AnalysisMenuEntry;
  selected: boolean;
  state: PluginAnalysisState;
  plugin: AnalysisPlugin | null;
  store: PluginAnalysisStore;
}) {
  const { _, i18n } = useLingui();
  const Icon = entry.icon;
  const lock = entry.action ? actionLock(entry.action, state, plugin) : null;
  const label = entryLabel(entry, _, i18n.locale);
  const description = entry.action
    ? (entry.action.subtitle ? pickText(entry.action.subtitle, i18n.locale) : '')
    : text(entry.description, _);
  return (
    <button
      type="button"
      data-entry={entry.id}
      data-locked={lock ? 'true' : undefined}
      aria-current={selected ? 'page' : undefined}
      onClick={() => store.selectEntry(entry.id)}
      title={lock ? `${label}: ${_(LOCK_MESSAGES[lock])}` : description ? `${label}: ${description}` : label}
      className="flex w-full items-center gap-2 rounded-[var(--radius-sm)] border px-2 py-1.5 text-left transition-colors focus-visible:outline focus-visible:outline-2"
      style={selected
        ? { borderColor: 'color-mix(in srgb, var(--accent), var(--border-subtle) 30%)', background: 'color-mix(in srgb, var(--accent), var(--surface-1) 86%)', outlineColor: 'var(--accent)' }
        : { borderColor: 'transparent', background: 'transparent', outlineColor: 'var(--accent)' }}
    >
      <span
        className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--radius-sm)]"
        style={{ background: selected ? 'color-mix(in srgb, var(--accent), var(--surface-1) 75%)' : 'var(--surface-2)', opacity: lock ? 0.6 : 1 }}
      >
        <Icon className="h-3.5 w-3.5" style={{ color: selected ? 'var(--accent)' : 'var(--text-muted)' }} aria-hidden />
      </span>
      <span className="min-w-0 flex-1">
        {/* Up to two lines each; the full text is the button's title. */}
        <span className="line-clamp-2 break-words text-xs font-semibold leading-snug" style={{ color: lock ? 'var(--text-muted)' : 'var(--text-strong)' }} data-role="entry-title">{label}</span>
        {lock ? (
          <span className="flex items-start gap-1 text-[11px] leading-snug" style={{ color: '#d97706' }} data-role="lock-reason">
            <Lock className="mt-px h-3 w-3 shrink-0" aria-hidden />
            <span className="line-clamp-2 break-words">{_(LOCK_MESSAGES[lock])}</span>
          </span>
        ) : description ? (
          <span className="line-clamp-2 break-words text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }} data-role="entry-subtitle">{description}</span>
        ) : null}
      </span>
      {entryBadge(entry.id, state, _)}
    </button>
  );
}

/** Left column: the plugin, its status and the menu. */
export function PluginAnalysisMenuPanel({ store = pluginAnalysisStore }: { store?: PluginAnalysisStore }) {
  const { _, i18n } = useLingui();
  const state = useAnalysisState(store);
  const plugin = selectedAnalysisPlugin(state);
  if (state.plugins.length === 0 && !state.job) return null;
  const entries = analysisMenuEntries(state);
  const sections = actionSections(state);
  const current = activeEntry(entries, state);
  const status = workspaceStatus(state);

  return (
    <Card className="flex flex-col overflow-hidden" style={{ maxHeight: "calc(100vh - var(--topbar-height) - 12px)" }}>
      <CardHeader
        left={(
          <h3 className="flex items-center gap-1.5 text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Sparkles className="h-3.5 w-3.5" style={{ color: 'var(--accent)' }} aria-hidden />
            {_(WORKSPACE_TITLE)}
          </h3>
        )}
      />
      {/* Scrolls inside the card with RayCraft's scrollbar, like the detail column. */}
      <div className="custom-scrollbar min-h-0 flex-1 space-y-2.5 overflow-y-auto px-2.5 pt-2 pb-3" data-testid="plugin-analysis-menu">
        {plugin && (
          <div className="flex items-center gap-2 rounded-[var(--radius-sm)] border px-2 py-1.5" style={{ background: 'var(--surface-1)', borderColor: 'var(--border-subtle)' }}>
            <StatusDot tone={STATUS_TONE[status]} label={_(STATUS_WORD[status])} />
            <div className="min-w-0 flex-1" data-testid="plugin-analysis-version">
              <div className="truncate text-xs font-semibold" style={{ color: 'var(--text-strong)' }} title={plugin.name}>{plugin.name}</div>
              {plugin.version && <div className="truncate text-[11px]" style={{ color: 'var(--text-muted)' }}>{_(versionMessage(plugin.version))}</div>}
            </div>
          </div>
        )}

        {state.plugins.length > 1 && (
          <label className="flex flex-col gap-1">
            <span className="ui-meta">{_(PLUGIN_LABEL)}</span>
            <select
              className="ui-select h-8 rounded-md border px-2 text-xs"
              style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)', color: 'var(--text-strong)' }}
              value={plugin?.id ?? ''}
              disabled={Boolean(state.job)}
              aria-label={_(PLUGIN_LABEL)}
              onChange={(event) => store.selectPlugin(event.target.value)}
            >
              {state.plugins.map((entry) => (
                <option key={entry.id} value={entry.id}>{entry.name}</option>
              ))}
            </select>
          </label>
        )}

        <nav aria-label={_(MENU_LABEL)} className="flex flex-col gap-1">
          {sections ? (
            <>
              {sections.map((section) => (
                <div key={section.group.id} className="flex flex-col gap-0.5" role="group" aria-labelledby={`ai-group-${section.group.id}`} data-group={section.group.id}>
                  <div id={`ai-group-${section.group.id}`} className="ui-meta truncate px-1 pt-1 text-[10.5px] font-semibold uppercase tracking-wide" style={{ color: 'var(--text-muted)' }}>
                    {pickText(section.group.title, i18n.locale)}
                  </div>
                  {section.actions.map((action) => {
                    const entry = entries.find((candidate) => candidate.action?.id === action.id)!;
                    return <MenuEntryButton key={entry.id} entry={entry} selected={entry.id === current.id} state={state} plugin={plugin} store={store} />;
                  })}
                </div>
              ))}
              <div className="mt-1 border-t pt-1.5" style={{ borderColor: 'var(--border-subtle)' }}>
                <MenuEntryButton entry={BUILTIN_ENTRIES[1]} selected={current.id === 'access'} state={state} plugin={plugin} store={store} />
              </div>
            </>
          ) : entries.map((entry) => (
            <MenuEntryButton key={entry.id} entry={entry} selected={entry.id === current.id} state={state} plugin={plugin} store={store} />
          ))}
        </nav>
      </div>
    </Card>
  );
}

// ------------------------------------------------------------------ right ----

function MainButton({ store, plugin, label }: { store: PluginAnalysisStore; plugin: AnalysisPlugin | null; label?: React.ReactNode }) {
  return (
    <Button
      variant="tinted-accent"
      size="sm"
      className="w-full gap-1.5"
      disabled={!plugin}
      onClick={() => { if (plugin) void store.start(plugin.id); }}
    >
      <Play className="h-3.5 w-3.5" aria-hidden />
      {label ?? <Trans>Analyze with plugin</Trans>}
    </Button>
  );
}

function IssueList({ result, plugin, state, store, rerun }: {
  result: FinishedJob;
  plugin: AnalysisPlugin | null;
  state: PluginAnalysisState;
  store: PluginAnalysisStore;
  /** "Analyze again"; `null` hides it (an action restarts from its form). */
  rerun: (() => void) | null;
}) {
  const { _ } = useLingui();
  const [expanded, setExpanded] = React.useState(false);
  const warnings = result.summary?.warnings ?? [];
  if (warnings.length === 0) return null;
  const issues = warnings.map((warning) => describeIssue(warning, plugin, state.access));
  const shown = expanded ? issues : issues.slice(0, VISIBLE_WARNINGS);
  const hidden = issues.length - shown.length;

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between text-xs font-semibold" style={{ color: 'var(--text-strong)' }}>
        <span>{_(WARNINGS_LABEL)}</span>
        <Badge tone="warning">{warnings.length}</Badge>
      </div>
      <ul className="space-y-1.5" data-testid="plugin-analysis-warnings">
        {shown.map((issue, index) => (
          <IssueCard
            key={`${issue.code}-${index}`}
            tone={issue.known ? ISSUE_TONE[issue.severity] : 'warning'}
            icon={issue.known ? ISSUE_ICON[issue.severity] : MessageSquareQuote}
            testId={`plugin-analysis-issue-${issue.code}`}
            title={issue.known && issue.title ? _(issue.title) : <Trans>Note from the plugin</Trans>}
            source={issue.known
              ? (issue.limitation ? _(issue.limitation) : null)
              : <><span className="font-semibold">{_(pluginSaysMessage(result.pluginName))}</span> <span data-testid="plugin-analysis-plugin-text">{issue.pluginText}</span></>}
            action={issue.action === 'openAccess' ? (
              <Button variant="secondary" size="sm" className="gap-1.5" onClick={() => store.selectEntry('access')}>
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden />
                {issue.code === 'geometry-unavailable' ? <Trans>Allow access to models</Trans> : <Trans>Open Access</Trans>}
              </Button>
            ) : issue.action === 'reanalyze' && plugin && rerun ? (
              <Button variant="secondary" size="sm" className="gap-1.5" onClick={rerun}>
                <RotateCcw className="h-3.5 w-3.5" aria-hidden />
                <Trans>Analyze again</Trans>
              </Button>
            ) : null}
          >
            {issue.known && issue.text ? _(issue.text) : null}
          </IssueCard>
        ))}
      </ul>
      {issues.length > VISIBLE_WARNINGS && (
        <Button variant="secondary" size="sm" className="w-full" aria-expanded={expanded} onClick={() => setExpanded((value) => !value)}>
          {hidden > 0 ? _(moreWarningsMessage(hidden)) : _(SHOW_FEWER)}
        </Button>
      )}
    </div>
  );
}

function ResultBody({ result, plugin, state, store, rerun, blocks }: {
  result: FinishedJob;
  plugin: AnalysisPlugin | null;
  state: PluginAnalysisState;
  store: PluginAnalysisStore;
  rerun: (() => void) | null;
  /** The action's result blocks, shown between the figures and the plugin's report. */
  blocks?: React.ReactNode;
}) {
  const { _, i18n } = useLingui();
  const view = describeJobResult(result);
  const summary = result.summary;
  const duration = jobDurationMs(state);
  const warnings = summary?.warnings ?? [];
  const showPluginReport = view.kind === 'ok' || view.kind === 'partial' || view.kind === 'failed';

  const facts: Array<[string, React.ReactNode]> = [];
  if (summary?.code) facts.push(['code', summary.code]);
  facts.push(['jobId', result.jobId]);
  if (summary?.resultId) facts.push(['resultId', summary.resultId]);
  if (result.actionId) facts.push(['action', result.actionId]);
  if (result.blocks) facts.push(['blocks', `${result.blocks.shown} / ${result.blocks.hidden} / ${result.blocks.invalid}`]);
  if (result.failure?.code) facts.push(['limit', result.failure.code]);
  if (result.sceneRevision !== null) facts.push(['sceneRevision', String(result.sceneRevision)]);
  facts.push(['plugin', result.pluginId]);
  if (plugin?.version) facts.push(['version', plugin.version]);
  if (view.kind === 'hostFailure') {
    facts.push(['failure', view.failureKind]);
    if (view.message) facts.push(['detail', view.message]);
  }
  warnings.forEach((warning, index) => {
    facts.push([`warning ${index + 1}`, `${warning.code}${warning.modelId ? ` · ${warning.modelId}` : ''} · ${warning.message}`]);
  });

  return (
    <>
      {summary && (summary.modelsTotal !== null || duration !== null || showPluginReport) && (
        <div className="flex flex-wrap gap-1.5" data-testid="plugin-analysis-metrics">
          {summary.modelsTotal !== null && (
            <MetricTile label={_(MODELS_SHORT_LABEL)} title={_(MODELS_LABEL)} value={_(modelsOfMessage(summary.modelsProcessed, summary.modelsTotal))} testId="plugin-analysis-metric-models" />
          )}
          <MetricTile label={_(WARNINGS_LABEL)} value={warnings.length} tone={warnings.length > 0 ? 'warning' : 'success'} testId="plugin-analysis-metric-warnings" />
          {duration !== null && <MetricTile label={_(DURATION_LABEL)} value={formatDuration(i18n, _, duration)} testId="plugin-analysis-metric-duration" />}
        </div>
      )}
      {!summary && duration !== null && (
        <div className="flex flex-wrap gap-1.5" data-testid="plugin-analysis-metrics">
          <MetricTile label={_(DURATION_LABEL)} value={formatDuration(i18n, _, duration)} testId="plugin-analysis-metric-duration" />
        </div>
      )}

      {blocks}

      <IssueList result={result} plugin={plugin} state={state} store={store} rerun={rerun} />

      {showPluginReport && summary && (
        <div
          className="rounded-[var(--radius-sm)] border p-2.5"
          style={{ background: 'var(--surface-1)', borderColor: 'var(--border-subtle)' }}
          data-testid="plugin-analysis-statement"
        >
          <div className="mb-1 flex items-center gap-1.5 text-[11px] font-medium" style={{ color: 'var(--text-muted)' }}>
            <FileText className="h-3.5 w-3.5 shrink-0" aria-hidden />
            <span className="min-w-0 truncate">{_(reportFromMessage(result.pluginName))}</span>
          </div>
          {/* The plugin's own words: text nodes only. */}
          <p className="text-sm font-semibold leading-snug" style={{ ...wrapText, color: 'var(--text-strong)' }}>{summary.title}</p>
          <p className="mt-1 text-xs leading-relaxed" style={{ ...wrapText, color: 'var(--text-muted)' }}>{summary.message}</p>
        </div>
      )}

      <Section title={_(DETAILS_LABEL)} icon={Wrench} testId="plugin-analysis-details">
        <FactList facts={facts} />
      </Section>
    </>
  );
}

function RunningBox({ job, store }: { job: NonNullable<PluginAnalysisState['job']>; store: PluginAnalysisStore }) {
  const { _ } = useLingui();
  const percent = progressPercent(job.progress ?? null);
  return (
    <div className="space-y-1.5" data-testid="plugin-analysis-running">
      <ProgressBar
        size="sm"
        ariaLabel={_(PROGRESS_LABEL)}
        indeterminate={percent === null}
        value={percent}
      />
      {job.progress && job.progress.total > 0 && (
        <div className="text-[11px] tabular-nums" style={{ color: 'var(--text-muted)' }}>
          {percent !== null
            ? _(progressPercentMessage(job.progress.done, job.progress.total, percent))
            : _(progressMessage(job.progress.done, job.progress.total))}
        </div>
      )}
      <Button
        variant="secondary"
        size="sm"
        className="w-full"
        disabled={job.cancelling || !job.jobId}
        onClick={() => { void store.cancel(); }}
      >
        {job.cancelling ? <Trans>Cancelling…</Trans> : <Trans>Cancel</Trans>}
      </Button>
    </div>
  );
}

function NoticeCard({ notice, store }: { notice: StartNotice; store: PluginAnalysisStore }) {
  const { _ } = useLingui();
  const lines = noticeLines(notice, _);
  return (
    <ul data-testid="plugin-analysis-notice" data-code={notice.kind === 'refused' ? notice.code : notice.kind}>
      <IssueCard
        tone="warning"
        icon={AlertTriangle}
        title={lines[0]}
        action={notice.kind === 'permission' ? (
          <Button variant="secondary" size="sm" className="gap-1.5" onClick={() => store.selectEntry('access')}>
            <ShieldCheck className="h-3.5 w-3.5" aria-hidden />
            <Trans>Open Access</Trans>
          </Button>
        ) : undefined}
      >
        {lines.slice(1).join('\n') || null}
      </IssueCard>
    </ul>
  );
}

function ActionSection({ store, state, plugin, action }: {
  store: PluginAnalysisStore;
  state: PluginAnalysisState;
  plugin: AnalysisPlugin | null;
  action: MenuAction;
}) {
  const { _, i18n } = useLingui();
  const own = stateOfAction(state, action.id);
  const job = own.job;
  const result = job ? null : own.result;
  const status = workspaceStatus(own);
  const lock = actionLock(action, state, plugin);
  const otherJob = state.job && state.job.actionId !== action.id ? state.job : null;
  const sceneless = action.scopes.every((scope) => scope === 'none');
  const at = job?.startedAt ?? result?.finishedAt ?? null;
  const StatusIcon = STATUS_ICON[status];
  const title = pickText(action.title, i18n.locale);
  const sentence = status === 'ready'
    ? _(sceneless ? ACTION_READY_SCENELESS : ACTION_READY)
    : status === 'running'
      ? _(actionRunningMessage(job?.pluginName ?? '', title))
      : statusSentence(status, own, plugin, _, sceneless);
  const notice = state.notice && (state.notice.kind !== 'refused' || state.notice.actionId === action.id) ? state.notice : null;

  return (
    <>
      {action.subtitle && (
        <p className="text-xs leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }} data-testid="plugin-analysis-action-subtitle">
          {pickText(action.subtitle, i18n.locale)}
        </p>
      )}
      <StatusCard
        tone={STATUS_TONE[status]}
        icon={StatusIcon}
        word={_(STATUS_WORD[status])}
        text={sentence}
        meta={at !== null ? _(atTimeMessage(clockTime(i18n, at))) : undefined}
        live
        testId="plugin-analysis-status"
      />

      {lock && (
        <ul data-testid="plugin-analysis-lock" data-reason={lock}>
          <IssueCard
            tone="warning"
            icon={Lock}
            title={_(LOCK_MESSAGES[lock])}
            source={lock === 'locked' && action.locked ? action.locked : null}
            action={lock === 'permissionScene' || lock === 'permissionMeshes' ? (
              <Button variant="secondary" size="sm" className="gap-1.5" onClick={() => store.selectEntry('access')}>
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden />
                <Trans>Open Access</Trans>
              </Button>
            ) : lock === 'blocked' ? (
              <Button variant="secondary" size="sm" className="gap-1.5" onClick={() => openSettingsModal('plugins')}>
                <Settings className="h-3.5 w-3.5" aria-hidden />
                <Trans>Open plugin settings</Trans>
              </Button>
            ) : undefined}
          />
        </ul>
      )}

      {otherJob && (
        <p className="flex items-start gap-1.5 text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }} data-testid="plugin-analysis-other-job">
          <Loader2 className="mt-px h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden />
          <span><Trans>Another job of the plugin is running. Start this one when it has finished.</Trans></span>
        </p>
      )}

      {job ? <RunningBox job={job} store={store} /> : plugin && (
        <ActionForm
          key={`${plugin.id}\u0000${action.id}`}
          store={store}
          state={state}
          pluginId={plugin.id}
          action={action}
          startable={!lock && !otherJob}
        />
      )}

      {notice && !job && <NoticeCard notice={notice} store={store} />}

      {result && (
        <div className="space-y-2" data-testid="plugin-analysis-result">
          <ResultBody
            result={result}
            plugin={plugin}
            state={own}
            store={store}
            rerun={null}
            blocks={result.blockEvents && (result.blockEvents.length > 0 || result.blocks)
              ? <ResultBlocks events={result.blockEvents} counts={result.blocks} />
              : null}
          />
        </div>
      )}

      <Section title={_(PRIVACY_LABEL)} icon={Lock} testId="plugin-analysis-privacy">
        <p className="leading-snug" style={wrapText}>
          {sceneless
            ? <Trans>This action receives no scene data. The plugin only works with its own data folder.</Trans>
            : <Trans>The plugin receives a description of the scene: models, positions, plates, printer and resin settings. No file paths and no printer network access.</Trans>}
          {!sceneless && action.requires.includes('meshRead') && plugin?.meshes && (
            <> <Trans>With your separate permission, RayCraft also shares model meshes.</Trans></>
          )}
        </p>
      </Section>
    </>
  );
}

function AnalyzeSection({ store, state, plugin }: { store: PluginAnalysisStore; state: PluginAnalysisState; plugin: AnalysisPlugin | null }) {
  const { _, i18n } = useLingui();
  const job = state.job;
  const result = job ? null : state.result;
  const status = workspaceStatus(state);
  const percent = progressPercent(job?.progress ?? null);
  const at = job?.startedAt ?? result?.finishedAt ?? null;
  const StatusIcon = STATUS_ICON[status];

  return (
    <>
      <StatusCard
        tone={STATUS_TONE[status]}
        icon={StatusIcon}
        word={_(STATUS_WORD[status])}
        text={statusSentence(status, state, plugin, _)}
        meta={at !== null ? _(atTimeMessage(clockTime(i18n, at))) : undefined}
        live
        testId="plugin-analysis-status"
        action={status === 'stale' && plugin ? (
          <Button variant="secondary" size="sm" className="gap-1.5" onClick={() => { void store.start(plugin.id); }} data-testid="plugin-analysis-reanalyze">
            <RotateCcw className="h-3.5 w-3.5" aria-hidden />
            <Trans>Analyze again</Trans>
          </Button>
        ) : undefined}
      />

      {job ? <RunningBox job={job} store={store} /> : <MainButton store={store} plugin={plugin} />}

      {state.notice && !job && state.notice.kind !== 'refused' && <NoticeCard notice={state.notice} store={store} />}

      {result && (
        <div className="space-y-2" data-testid="plugin-analysis-result">
          <ResultBody result={result} plugin={plugin} state={state} store={store} rerun={plugin ? () => { void store.start(plugin.id); } : null} />
        </div>
      )}

      <Section title={_(PRIVACY_LABEL)} icon={Lock} testId="plugin-analysis-privacy">
        <p className="leading-snug" style={wrapText}>
          <Trans>The plugin receives a description of the scene: models, positions, plates, printer and resin settings. No file paths and no printer network access.</Trans>
          {plugin?.meshes && (
            <> <Trans>With your separate permission, RayCraft also shares model meshes.</Trans></>
          )}
        </p>
      </Section>
    </>
  );
}

const ACCESS_SENTENCE: Record<'sceneAndModels' | 'sceneOnly' | 'off', MessageDescriptor> = {
  sceneAndModels: msg`The plugin may read the scene description and the shapes of the models.`,
  sceneOnly: msg`The plugin may read the scene description, but not the shapes of the models.`,
  off: msg`The plugin may not read anything. Turn on “May read the scene” to analyze.`,
};

function AccessSection({ store, state, plugin }: { store: PluginAnalysisStore; state: PluginAnalysisState; plugin: AnalysisPlugin | null }) {
  const { _ } = useLingui();
  const level = accessLevel(state.access);
  return (
    <div className="space-y-2" data-testid="plugin-analysis-access">
      {level && (
        <StatusCard
          tone={level === 'sceneAndModels' ? 'success' : level === 'sceneOnly' ? 'info' : 'neutral'}
          icon={level === 'off' ? Lock : ShieldCheck}
          word={`${_(ACCESS_STATUS_WORD)}: ${_(ACCESS_WORD[level])}`}
          text={_(ACCESS_SENTENCE[level])}
          live
          testId="plugin-analysis-access-status"
        />
      )}
      {plugin && (
        <PluginReadPermissionControl
          key={plugin.id}
          pluginId={plugin.id}
          pluginName={plugin.name}
          onChanged={() => { void store.refreshAccess(plugin.id); }}
        />
      )}
      {plugin && !plugin.meshes && (
        <p className="flex items-start gap-1.5 text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }} data-testid="plugin-analysis-no-meshes">
          <Info className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden />
          <span><Trans>This plugin package does not ask for the shapes of the models, so there is no switch for them.</Trans></span>
        </p>
      )}
      <Button variant="secondary" size="sm" className="w-full gap-1.5" onClick={() => openSettingsModal('plugins')}>
        <Settings className="h-3.5 w-3.5" aria-hidden />
        <Trans>Open plugin settings</Trans>
      </Button>
    </div>
  );
}

/** Right column: what the chosen menu entry offers, its status and result. */
export function PluginAnalysisDetailPanel({ store = pluginAnalysisStore }: { store?: PluginAnalysisStore }) {
  const { _, i18n } = useLingui();
  const state = useAnalysisState(store);
  const plugin = selectedAnalysisPlugin(state);
  if (state.plugins.length === 0 && !state.job) return null;
  const entries = analysisMenuEntries(state);
  const current = activeEntry(entries, state);
  const Icon = current.icon;

  return (
    <Card className="flex flex-col overflow-hidden" style={{ maxHeight: "calc(100vh - var(--topbar-height) - 12px)" }}>
      <CardHeader
        left={(
          <h3 className="flex items-center gap-1.5 text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Icon className="h-3.5 w-3.5" style={{ color: 'var(--accent)' }} aria-hidden />
            <span className="min-w-0 truncate" title={entryLabel(current, _, i18n.locale)}>{entryLabel(current, _, i18n.locale)}</span>
          </h3>
        )}
      />
      <div className="custom-scrollbar min-h-0 flex-1 space-y-2 overflow-y-auto px-2.5 pt-2 pb-3" data-testid="plugin-analysis-detail" data-entry={current.id}>
        {current.action
          ? <ActionSection store={store} state={state} plugin={plugin} action={current.action} />
          : current.id === 'access'
            ? <AccessSection store={store} state={state} plugin={plugin} />
            : <AnalyzeSection store={store} state={state} plugin={plugin} />}
      </div>
    </Card>
  );
}
