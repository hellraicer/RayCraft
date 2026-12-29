"use client";

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Trans } from '@lingui/react/macro';
import { AlertTriangle, ScanSearch, Settings, ShieldCheck, Sparkles, X, type LucideIcon } from 'lucide-react';
import { Button, Card, CardHeader, IconButton, ProgressBar, Spinner } from '@/components/atoms';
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

/*
 * The AI Analysis workspace: the plugin's menu on the left, the chosen entry's
 * options and result on the right, the 3D view in between as in every mode.
 *
 * Everything a plugin writes (title, message, warnings) is rendered as plain
 * text nodes, labelled as the plugin's statement: no markup, no links, nothing
 * interpreted. All state lives in the job store, so leaving the mode and
 * coming back keeps the running job, the result and the chosen menu entry.
 *
 * Interpolating messages stay at module scope: React Compiler can rename locals
 * inside a component out from under the catalog id.
 */

const runningMessage = (pluginName: string) => msg`Analyzing with ${pluginName}…`;
const progressMessage = (done: number, total: number) => msg`Step ${done} of ${total}`;
const permissionMessage = (pluginName: string) =>
  msg`${pluginName} may not read the scene yet. Turn on “May read the scene” under Access, then try again.`;
const notApplicableMessage = (pluginName: string) =>
  msg`${pluginName} cannot read the scene with this RayCraft version.`;
const startFailedMessage = (pluginName: string, detail: string) =>
  msg`${pluginName} could not be started: ${detail}`;
const resultFromMessage = (pluginName: string) => msg`Result from ${pluginName}`;
const modelsMessage = (processed: number, total: number) => msg`${processed} of ${total} models processed`;
const warningsMessage = (count: number) => msg`Warnings (${count})`;
const unknownCodeMessage = (code: string) =>
  msg`The plugin reported an error RayCraft does not know (${code}). Its own description follows.`;
const versionMessage = (version: string) => msg`Version ${version}`;

const STATUS_MESSAGES: Record<'ok' | 'partial' | 'failed', MessageDescriptor> = {
  ok: msg({ message: 'OK', context: 'plugin analysis status' }),
  partial: msg({ message: 'Partial', context: 'plugin analysis status' }),
  failed: msg({ message: 'Failed', context: 'plugin analysis status' }),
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
const PLUGIN_LABEL = msg`Plugin`;
const DISMISS_LABEL = msg`Dismiss result`;
const WORKSPACE_TITLE = msg({ message: 'AI Analysis', comment: 'Title of the plugin menu panel in the AI Analysis workspace; same as the top bar step.' });
const MENU_LABEL = msg`Plugin menu`;

/**
 * One entry of the left menu. RayCraft's own entries carry a catalog message;
 * entries a plugin declares later (step 3, manifest menu) carry its plain text.
 */
export type AnalysisMenuEntry = {
  id: string;
  label: MessageDescriptor | string;
  icon: LucideIcon;
};

/** RayCraft's own entries: only what works today. */
const BUILTIN_ENTRIES: readonly AnalysisMenuEntry[] = [
  { id: DEFAULT_ANALYSIS_ENTRY, label: msg({ message: 'Analysis', context: 'AI Analysis menu entry' }), icon: ScanSearch },
  { id: 'access', label: msg({ message: 'Access', context: 'AI Analysis menu entry: read permissions' }), icon: ShieldCheck },
];

/**
 * The workspace menu. Step 3 (menu from the plugin manifest) appends the selected
 * plugin's declared entries here; the panels render whatever this returns.
 */
export function analysisMenuEntries(): AnalysisMenuEntry[] {
  return [...BUILTIN_ENTRIES];
}

function activeEntry(entries: AnalysisMenuEntry[], state: PluginAnalysisState): AnalysisMenuEntry {
  return entries.find((entry) => entry.id === state.activeEntryId) ?? entries[0];
}

function entryLabel(entry: AnalysisMenuEntry, translate: (descriptor: MessageDescriptor) => string): string {
  return typeof entry.label === 'string' ? entry.label : translate(entry.label);
}

function useAnalysisState(store: PluginAnalysisStore): PluginAnalysisState {
  return React.useSyncExternalStore(store.subscribe, store.getState, store.getState);
}

function noticeText(notice: StartNotice, translate: (descriptor: MessageDescriptor) => string): string[] {
  if (notice.kind === 'permission') return [translate(permissionMessage(notice.pluginName))];
  if (notice.kind === 'notApplicable') {
    const lines = [translate(notApplicableMessage(notice.pluginName))];
    if (notice.reason) {
      const readable = describeSideloadError(notice.reason);
      lines.push(readable ? translate(readable) : notice.reason);
    }
    return lines;
  }
  return [translate(startFailedMessage(notice.pluginName, notice.detail))];
}

const textBlock: React.CSSProperties = { whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' };

function ResultView({ result, onDismiss }: { result: FinishedJob; onDismiss: () => void }) {
  const { _ } = useLingui();
  const view = describeJobResult(result);
  return (
    <div
      className="rounded-md border p-2"
      style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      data-testid="plugin-analysis-result"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="ui-meta" style={{ color: 'var(--text-muted)' }}>{_(resultFromMessage(result.pluginName))}</div>
        <IconButton variant="ghost" size="xs" aria-label={_(DISMISS_LABEL)} onClick={onDismiss}>
          <X className="h-3.5 w-3.5" style={{ color: 'var(--text-muted)' }} />
        </IconButton>
      </div>

      {view.kind === 'cancelled' && (
        <p className="text-xs"><Trans>The analysis was cancelled.</Trans></p>
      )}

      {view.kind === 'hostFailure' && (
        <div className="text-xs" style={{ color: '#fca5a5' }}>
          <p>{_(HOST_FAILURE_MESSAGES[view.failureKind] ?? HOST_FAILURE_FALLBACK)}</p>
          {view.message && <p className="mt-1" style={{ ...textBlock, color: 'var(--text-muted)' }}>{view.message}</p>}
        </div>
      )}

      {(view.kind === 'ok' || view.kind === 'partial' || view.kind === 'failed') && (
        <div className="space-y-1.5 text-xs">
          <div className="flex flex-wrap items-center gap-1.5">
            <span
              className="rounded-full border px-1.5 py-0.5 text-[11px] font-semibold"
              data-testid="plugin-analysis-status"
              style={{
                borderColor: 'var(--border-subtle)',
                color: view.kind === 'ok' ? 'var(--success)' : view.kind === 'partial' ? '#d97706' : '#fca5a5',
              }}
            >
              {_(STATUS_MESSAGES[view.kind])}
            </span>
            {view.summary.modelsTotal !== null && (
              <span className="ui-meta">{_(modelsMessage(view.summary.modelsProcessed, view.summary.modelsTotal))}</span>
            )}
          </div>
          {view.codeUnknown && view.summary.code && (
            <p style={{ color: '#fca5a5' }}>{_(unknownCodeMessage(view.summary.code))}</p>
          )}
          {/* The plugin's own words: text nodes only. */}
          <blockquote
            className="border-l-2 pl-2"
            style={{ borderColor: 'var(--border-subtle)' }}
            data-testid="plugin-analysis-statement"
          >
            <div className="ui-meta"><Trans>The plugin reports:</Trans></div>
            <p className="font-semibold" style={{ ...textBlock, color: 'var(--text-strong)' }}>{view.summary.title}</p>
            <p style={textBlock}>{view.summary.message}</p>
            {view.summary.warnings.length > 0 && (
              <div className="mt-1">
                <div className="ui-meta">{_(warningsMessage(view.summary.warnings.length))}</div>
                <ul className="list-disc pl-4">
                  {view.summary.warnings.map((warning, index) => (
                    <li key={`${warning.code}-${index}`} style={textBlock}>
                      <span className="font-mono">{warning.code}</span>
                      {': '}
                      {warning.message}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </blockquote>
        </div>
      )}

      {result.stale === true && (
        <p className="mt-1.5 flex items-start gap-1 text-xs" style={{ color: '#d97706' }} data-testid="plugin-analysis-stale">
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span><Trans>Out of date: the scene has changed since the plugin read it.</Trans></span>
        </p>
      )}
    </div>
  );
}

/** Left column: plugin choice, the menu, the plugin's version. */
export function PluginAnalysisMenuPanel({ store = pluginAnalysisStore }: { store?: PluginAnalysisStore }) {
  const { _ } = useLingui();
  const state = useAnalysisState(store);
  const plugin = selectedAnalysisPlugin(state);
  if (state.plugins.length === 0 && !state.job) return null;
  const entries = analysisMenuEntries();
  const current = activeEntry(entries, state);

  return (
    <Card>
      <CardHeader
        left={(
          <h3 className="flex items-center gap-1.5 text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Sparkles className="h-3.5 w-3.5" />
            {_(WORKSPACE_TITLE)}
          </h3>
        )}
      />
      <div className="px-2.5 pt-2 pb-3 space-y-2" data-testid="plugin-analysis-menu">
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
          {entries.map((entry) => {
            const Icon = entry.icon;
            const selected = entry.id === current.id;
            return (
              <button
                key={entry.id}
                type="button"
                data-entry={entry.id}
                aria-current={selected ? 'page' : undefined}
                onClick={() => store.selectEntry(entry.id)}
                className="flex w-full items-center gap-2 rounded-md border px-2 py-1.5 text-left text-xs font-semibold transition-colors"
                style={selected
                  ? { borderColor: 'color-mix(in srgb, var(--accent), white 8%)', background: 'color-mix(in srgb, var(--accent), var(--surface-0) 84%)', color: 'var(--text-strong)' }
                  : { borderColor: 'var(--border-subtle)', background: 'var(--surface-1)', color: 'var(--text-strong)' }}
              >
                <Icon className="h-3.5 w-3.5 shrink-0" style={{ color: selected ? 'var(--accent)' : 'var(--text-muted)' }} />
                <span className="min-w-0 truncate">{entryLabel(entry, _)}</span>
              </button>
            );
          })}
        </nav>

        {plugin && (
          <div className="ui-meta" style={{ ...textBlock, color: 'var(--text-muted)' }} data-testid="plugin-analysis-version">
            {plugin.name}
            {plugin.version ? <> · {_(versionMessage(plugin.version))}</> : null}
          </div>
        )}
      </div>
    </Card>
  );
}

function AnalyzeSection({ store, state, plugin }: { store: PluginAnalysisStore; state: PluginAnalysisState; plugin: AnalysisPlugin | null }) {
  const { _ } = useLingui();
  const job = state.job;
  return (
    <>
      {job ? (
        <div className="space-y-1.5" data-testid="plugin-analysis-running">
          <div className="flex items-center gap-1.5 text-xs">
            <Spinner size="sm" />
            <span>{_(runningMessage(job.pluginName))}</span>
          </div>
          <ProgressBar
            size="xs"
            indeterminate={!job.progress || job.progress.total <= 0}
            value={job.progress && job.progress.total > 0 ? (job.progress.done / job.progress.total) * 100 : null}
          />
          {job.progress && job.progress.total > 0 && (
            <div className="ui-meta">{_(progressMessage(job.progress.done, job.progress.total))}</div>
          )}
          <Button
            variant="secondary"
            size="sm"
            disabled={job.cancelling || !job.jobId}
            onClick={() => { void store.cancel(); }}
          >
            {job.cancelling ? <Trans>Cancelling…</Trans> : <Trans>Cancel</Trans>}
          </Button>
        </div>
      ) : (
        <Button
          variant="tinted-accent"
          size="sm"
          className="w-full"
          disabled={!plugin}
          onClick={() => { if (plugin) void store.start(plugin.id); }}
        >
          <Trans>Analyze with plugin</Trans>
        </Button>
      )}

      {state.notice && !job && (
        <div className="space-y-0.5 text-xs" style={{ color: '#d97706' }} role="status" data-testid="plugin-analysis-notice">
          {noticeText(state.notice, _).map((line, index) => (
            <p key={index} style={textBlock}>{line}</p>
          ))}
        </div>
      )}

      {state.result && !job && <ResultView result={state.result} onDismiss={() => store.dismissResult()} />}

      <p className="text-[10px] leading-snug" style={{ color: 'var(--text-muted)' }}>
        <Trans>The plugin receives a description of the scene: models, positions, plates, printer and resin settings. No file paths and no printer network access.</Trans>
        {plugin?.meshes && (
          <> <Trans>With your separate permission, RayCraft also shares model meshes.</Trans></>
        )}
      </p>
    </>
  );
}

function AccessSection({ plugin }: { plugin: AnalysisPlugin | null }) {
  return (
    <div className="space-y-2" data-testid="plugin-analysis-access">
      {plugin && <PluginReadPermissionControl key={plugin.id} pluginId={plugin.id} pluginName={plugin.name} />}
      <Button variant="secondary" size="sm" className="w-full gap-1.5" onClick={() => openSettingsModal('plugins')}>
        <Settings className="h-3.5 w-3.5" />
        <Trans>Open plugin settings</Trans>
      </Button>
    </div>
  );
}

/** Right column: what the chosen menu entry offers, and its result. */
export function PluginAnalysisDetailPanel({ store = pluginAnalysisStore }: { store?: PluginAnalysisStore }) {
  const { _ } = useLingui();
  const state = useAnalysisState(store);
  const plugin = selectedAnalysisPlugin(state);
  if (state.plugins.length === 0 && !state.job) return null;
  const entries = analysisMenuEntries();
  const current = activeEntry(entries, state);
  const Icon = current.icon;

  return (
    <Card>
      <CardHeader
        left={(
          <h3 className="flex items-center gap-1.5 text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Icon className="h-3.5 w-3.5" />
            {entryLabel(current, _)}
          </h3>
        )}
      />
      <div className="px-2.5 pt-2 pb-3 space-y-2" data-testid="plugin-analysis-detail" data-entry={current.id}>
        {current.id === 'access'
          ? <AccessSection plugin={plugin} />
          : <AnalyzeSection store={store} state={state} plugin={plugin} />}
      </div>
    </Card>
  );
}
