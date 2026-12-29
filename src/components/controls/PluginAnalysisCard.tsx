"use client";

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Trans } from '@lingui/react/macro';
import { AlertTriangle, Plug, X } from 'lucide-react';
import { Button, Card, CardHeader, IconButton, ProgressBar, Spinner } from '@/components/atoms';
import { describeSideloadError } from '@/components/settings/SideloadedPluginDialogs';
import {
  describeJobResult,
  pluginAnalysisStore,
  type FinishedJob,
  type PluginAnalysisStore,
  type StartNotice,
} from '@/features/plugins/pluginAnalysis';

/*
 * "Analyze with plugin" in the Analysis panels. Everything a plugin writes
 * (title, message, warnings) is rendered as plain text nodes, labelled as the
 * plugin's statement: no markup, no links, nothing interpreted.
 *
 * Interpolating messages stay at module scope: React Compiler can rename locals
 * inside a component out from under the catalog id.
 */

const runningMessage = (pluginName: string) => msg`Analyzing with ${pluginName}…`;
const progressMessage = (done: number, total: number) => msg`Step ${done} of ${total}`;
const permissionMessage = (pluginName: string) =>
  msg`${pluginName} may not read the scene yet. Turn on “May read the scene” for it in Settings › Plugins, then try again.`;
const notApplicableMessage = (pluginName: string) =>
  msg`${pluginName} cannot read the scene with this RayCraft version.`;
const startFailedMessage = (pluginName: string, detail: string) =>
  msg`${pluginName} could not be started: ${detail}`;
const resultFromMessage = (pluginName: string) => msg`Result from ${pluginName}`;
const modelsMessage = (processed: number, total: number) => msg`${processed} of ${total} models processed`;
const warningsMessage = (count: number) => msg`Warnings (${count})`;
const unknownCodeMessage = (code: string) =>
  msg`The plugin reported an error RayCraft does not know (${code}). Its own description follows.`;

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
      className="mt-2 rounded-md border p-2"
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

export function PluginAnalysisCard({ store = pluginAnalysisStore }: { store?: PluginAnalysisStore }) {
  const { _ } = useLingui();
  const state = React.useSyncExternalStore(store.subscribe, store.getState, store.getState);
  const [chosenId, setChosenId] = React.useState<string | null>(null);
  const plugins = state.plugins;
  const selectedId = plugins.some((plugin) => plugin.id === chosenId) ? chosenId : (plugins[0]?.id ?? null);
  const job = state.job;
  if (plugins.length === 0 && !job) return null;

  return (
    <Card>
      <CardHeader
        left={(
          <h3 className="flex items-center gap-1.5 text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Plug className="h-3.5 w-3.5" />
            <Trans>Plugin Analysis</Trans>
          </h3>
        )}
      />
      <div className="px-2.5 pt-2 pb-3 space-y-2">
        {plugins.length > 1 && (
          <label className="flex flex-col gap-1">
            <span className="ui-meta">{_(PLUGIN_LABEL)}</span>
            <select
              className="ui-select h-8 rounded-md border px-2 text-xs"
              style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)', color: 'var(--text-strong)' }}
              value={selectedId ?? ''}
              disabled={Boolean(job)}
              aria-label={_(PLUGIN_LABEL)}
              onChange={(event) => setChosenId(event.target.value)}
            >
              {plugins.map((plugin) => (
                <option key={plugin.id} value={plugin.id}>{plugin.name}</option>
              ))}
            </select>
          </label>
        )}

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
            disabled={!selectedId}
            onClick={() => { if (selectedId) void store.start(selectedId); }}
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
          {plugins.find((plugin) => plugin.id === selectedId)?.meshes && (
            <> <Trans>With your separate permission, RayCraft also shares model meshes.</Trans></>
          )}
        </p>
      </div>
    </Card>
  );
}
