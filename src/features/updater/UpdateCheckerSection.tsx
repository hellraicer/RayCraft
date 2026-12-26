'use client';

import React from 'react';
import ReactMarkdown from 'react-markdown';
import {
  AlertTriangle,
  Check,
  CloudOff,
  Download,
  ExternalLink,
  Package,
  RotateCcw,
} from 'lucide-react';
import { RAYCRAFT_RELEASES_URL, flushSceneAutosave, hasUnsavedSceneChanges, isHeadlessRunning } from '@/features/updater/updateBridge';
import { StructuredDialogModal } from '@/components/ui/StructuredDialogModal';
import { Button, Spinner } from '@/components/atoms';
import { useUpdateChecker } from '@/features/updater/useUpdateChecker';
import type { UpdateState } from '@/features/updater/useUpdateChecker';
import type { UpdateInfo } from '@/features/updater/updateBridge';
import { enableAllowSameVersionForSession } from '@/features/updater/debugForceSession';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import {
  describeUpdateError,
  formatUpdateDownloadedBytes,
  formatUpdateReadyToInstall,
  formatUpdateVersionChip,
  formatUpdateVersionReady,
} from '@/features/updater/updaterMessages';
import { useLocaleFormat } from '@/hooks/useLocaleFormat';
import type { UnitFormat } from '@/utils/unitFormatting';

// Helpers
// ---------------------------------------------------------------------------

function formatBytes(bytes: number, fmt: UnitFormat): string {
  if (bytes < 1024) return fmt.quantity(bytes, 0, 'B');
  if (bytes < 1024 * 1024) return fmt.quantity(bytes / 1024, 1, 'KB');
  return fmt.quantity(bytes / (1024 * 1024), 1, 'MB');
}

async function openExternal(url: string): Promise<void> {
  try {
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke('open_external_url', { url });
  } catch {
    window.open(url, '_blank');
  }
}

function ProgressBar({ pct }: { pct: number }) {
  return (
    <div
      className="w-full h-1.5 rounded-full overflow-hidden"
      style={{ background: 'color-mix(in srgb, var(--surface-2), transparent 20%)' }}
    >
      <div
        className="h-full rounded-full transition-all duration-200 ease-out"
        style={{
          width: `${Math.min(pct, 100)}%`,
          background: 'linear-gradient(90deg, var(--accent), var(--accent-secondary))',
        }}
      />
    </div>
  );
}

function CenterIcon({ tone, children }: { tone: string; children: React.ReactNode }) {
  return (
    <span
      className="inline-flex h-12 w-12 shrink-0 items-center justify-center rounded-xl border"
      style={{
        borderColor: `color-mix(in srgb, ${tone}, var(--border-subtle) 40%)`,
        background: `color-mix(in srgb, ${tone}, var(--surface-1) 82%)`,
        color: tone,
      }}
    >
      {children}
    </span>
  );
}

// ---------------------------------------------------------------------------
// State renderers
// ---------------------------------------------------------------------------

function IdleState({ onCheck }: { onCheck: () => void }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-4 py-16 text-center">
      <span className="block text-sm" style={{ color: 'var(--text-muted)' }}>
        <Trans>RayCraft only checks for new versions. Nothing is downloaded or installed without your confirmation.</Trans>
      </span>
      <Button
        variant="secondary"
        size="auto"
        onClick={onCheck}
        className="!h-10 px-8 text-sm inline-flex items-center justify-center gap-1.5"
      >
        <RotateCcw className="h-4 w-4" />
        <Trans>Check for Updates</Trans>
      </Button>
    </div>
  );
}

function CheckingState() {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-4 py-16">
      <div className="flex flex-col items-center gap-3 text-center">
        <CenterIcon tone="var(--accent)"><Spinner size="xl" /></CenterIcon>
        <span className="min-w-0">
          <span className="block text-lg font-bold" style={{ color: 'var(--text-strong)' }}>
            <Trans>Checking for Updates…</Trans>
          </span>
          <span className="block text-sm mt-1.5 font-medium" style={{ color: 'var(--text-muted)' }}>
            <Trans>Reading the RayCraft update feed</Trans>
          </span>
        </span>
      </div>
    </div>
  );
}

function UpToDateState({ onCheck }: { onCheck: () => void }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-8 py-16">
      <div className="flex flex-col items-center gap-3 text-center">
        <CenterIcon tone="var(--success)"><Check className="h-6 w-6" /></CenterIcon>
        <span className="min-w-0">
          <span className="block text-lg font-bold" style={{ color: 'var(--success)' }}>
            <Trans>Up to date</Trans>
          </span>
          <span className="block text-sm mt-1.5 font-medium" style={{ color: 'var(--text-muted)' }}>
            <Trans>You’re on the latest version</Trans>
          </span>
        </span>
      </div>
      <Button
        variant="secondary"
        size="auto"
        onClick={onCheck}
        className="!h-10 px-8 text-sm inline-flex items-center justify-center gap-1.5"
      >
        <RotateCcw className="h-4 w-4" />
        <Trans>Check Again</Trans>
      </Button>
    </div>
  );
}

function AvailableState({
  state: s,
  onDownload,
  onCheck,
}: {
  state: UpdateState & { status: 'available' };
  onDownload: (info: UpdateInfo) => void;
  onCheck: () => void;
}) {
  const { _ } = useLingui();
  const info = s.info;
  const [showConfirm, setShowConfirm] = React.useState(false);
  const [unsaved, setUnsaved] = React.useState(false);
  const [acceptLoss, setAcceptLoss] = React.useState(false);

  const openConfirm = () => {
    setUnsaved(hasUnsavedSceneChanges());
    setAcceptLoss(false);
    setShowConfirm(true);
  };

  const confirmInstall = async () => {
    // Work may have changed while the dialog was open: ask again.
    if (hasUnsavedSceneChanges() && !acceptLoss) {
      setUnsaved(true);
      return;
    }
    setShowConfirm(false);
    // Bound to this version and signature; the last question comes after the download.
    onDownload(info);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col space-y-2">
      <div className="flex flex-col items-center gap-2.5 text-center">
        <span
          className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border"
          style={{
            borderColor: 'color-mix(in srgb, var(--accent-secondary), var(--border-subtle) 40%)',
            background: 'color-mix(in srgb, var(--accent-secondary), var(--surface-1) 82%)',
            color: 'var(--accent-secondary)',
          }}
        >
          <Download className="h-4 w-4" />
        </span>
        <span className="min-w-0">
          <span className="block text-base font-bold" style={{ color: 'var(--accent-secondary)' }}>
            <Trans>Update Available</Trans>
          </span>
          <span className="block text-xs mt-1 font-medium" style={{ color: 'var(--text-muted)' }}>
            {info.version === info.currentVersion
              ? formatUpdateVersionChip(info.version, _)
              : formatUpdateVersionReady(info.version, _)}
          </span>
        </span>
      </div>

      {info.body && (
        <div
          className="flex-1 min-h-0 overflow-y-auto custom-scrollbar rounded-md border px-3 py-3 text-xs leading-relaxed"
          style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-0)', color: 'var(--text-muted)' }}
        >
          <div className="prose prose-invert max-w-none prose-sm prose-p:text-xs prose-li:text-xs prose-a:text-[var(--accent)] prose-strong:text-[var(--text-strong)]" style={{ color: 'var(--text-muted)' }}>
            <ReactMarkdown>{info.body}</ReactMarkdown>
          </div>
        </div>
      )}

      {!info.installSupported && (
        <div className="rounded-md border px-3 py-2.5 text-xs leading-relaxed" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-0)', color: 'var(--text-muted)' }}>
          <Trans>This is a portable copy. It does not update itself: download the new version from the release page and replace the folder.</Trans>
        </div>
      )}

      <div className={info.installSupported ? 'grid grid-cols-3 gap-2' : 'grid grid-cols-2 gap-2'}>
        <Button variant="secondary" size="md" onClick={onCheck} className="inline-flex items-center justify-center gap-1.5">
          <RotateCcw className="h-3.5 w-3.5" />
          <Trans>Check for Updates</Trans>
        </Button>
        <Button
          variant="secondary"
          size="md"
          className="inline-flex items-center justify-center gap-1.5"
          onClick={() => { void openExternal(info.releaseUrl); }}
        >
          <ExternalLink className="h-3.5 w-3.5" />
          <Trans>View on GitHub</Trans>
        </Button>
        {info.installSupported && (
          <Button variant="tinted-accent" size="md" onClick={openConfirm} className="inline-flex items-center justify-center gap-1.5">
            <Download className="h-3.5 w-3.5" />
            <Trans>Install…</Trans>
          </Button>
        )}
      </div>
      <StructuredDialogModal
        open={showConfirm}
        ariaLabel={_(msg`Confirm update and restart`)}
        title={_(msg`Download and install the update?`)}
        subtitle={formatUpdateReadyToInstall(info.version, _)}
        icon={<Download className="h-4 w-4" />}
        iconTone="warning"
        onClose={() => setShowConfirm(false)}
        onBackdropClick={() => setShowConfirm(false)}
        actions={
          <>
            <Button variant="secondary" size="auto" className="!h-9 px-4 text-xs" onClick={() => setShowConfirm(false)}>{_(msg`Cancel`)}</Button>
            <Button
              variant="tinted-accent"
              size="auto"
              className="!h-9 px-4 text-xs inline-flex items-center justify-center gap-1.5"
              disabled={unsaved && !acceptLoss}
              onClick={() => { void confirmInstall(); }}
            >
              {_(msg`Download and install`)}
            </Button>
          </>
        }
      >
        <div className="space-y-3 text-xs leading-relaxed" style={{ color: 'var(--text-muted)' }}>
          <p>
            <Trans>RayCraft downloads the installer from the RayCraft release page and checks its signature. Then RayCraft closes and the installer opens with its normal window, so you see every step.</Trans>
          </p>
          {unsaved ? (
            <div className="rounded-md border px-3 py-2.5 flex gap-2.5" style={{ borderColor: 'color-mix(in srgb, var(--danger), var(--border-subtle) 40%)', background: 'color-mix(in srgb, var(--danger), var(--surface-1) 90%)' }}>
              <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" style={{ color: 'var(--danger)' }} />
              <div className="space-y-2">
                <p style={{ color: 'var(--text-strong)', fontWeight: 600 }}>
                  <Trans>The open scene has unsaved changes.</Trans>
                </p>
                <p>
                  <Trans>Cancel and save the scene first. If you continue, only the recovery autosave is kept; the changes are not written to your scene file.</Trans>
                </p>
                <label className="flex items-center gap-2 cursor-pointer">
                  <input type="checkbox" checked={acceptLoss} onChange={(e) => setAcceptLoss(e.target.checked)} />
                  <span><Trans>Continue without saving</Trans></span>
                </label>
              </div>
            </div>
          ) : (
            <p><Trans>The open scene has no unsaved changes.</Trans></p>
          )}
        </div>
      </StructuredDialogModal>
    </div>
  );
}

function DownloadingState({ state: s }: { state: UpdateState & { status: 'downloading' } }) {
  const { _ } = useLingui();
  const fmt = useLocaleFormat();
  const { contentLength, downloaded } = s.progress;
  const pctValue = contentLength > 0 ? (downloaded / contentLength) * 100 : 0;
  const pct = fmt.fixed(pctValue, 1);

  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-4 py-16">
      <div className="flex flex-col items-center gap-3 text-center">
        <CenterIcon tone="var(--accent)"><Spinner size="xl" /></CenterIcon>
        <span className="min-w-0">
          <span className="block text-lg font-bold" style={{ color: 'var(--text-strong)' }}>
            <Trans>Downloading update</Trans>
          </span>
          <span className="block text-sm mt-1.5 font-medium" style={{ color: 'var(--text-muted)' }}>
            {formatUpdateDownloadedBytes(formatBytes(downloaded, fmt), formatBytes(contentLength, fmt), pct, _)}
          </span>
        </span>
      </div>
      <div className="w-full max-w-sm">
        <ProgressBar pct={pctValue} />
      </div>
    </div>
  );
}

/**
 * Download verified. Right before the installer closes RayCraft: check the
 * scene again (it may have changed during the download), write the recovery
 * autosave and ask again when it failed or there is unsaved work.
 */
function ReadyState({
  state: s,
  onInstall,
  onCancel,
}: {
  state: UpdateState & { status: 'ready' };
  onInstall: (info: UpdateInfo) => void;
  onCancel: (info: UpdateInfo) => void;
}) {
  const { _ } = useLingui();
  const [unsaved, setUnsaved] = React.useState(() => hasUnsavedSceneChanges());
  const [autosaveFailed, setAutosaveFailed] = React.useState(false);
  const [acceptLoss, setAcceptLoss] = React.useState(false);
  const [busy, setBusy] = React.useState(false);
  const [headlessRunning, setHeadlessRunning] = React.useState(false);

  React.useEffect(() => {
    let alive = true;
    void isHeadlessRunning().then((running) => { if (alive) setHeadlessRunning(running); });
    return () => { alive = false; };
  }, []);

  const install = async () => {
    setBusy(true);
    const unsavedBefore = hasUnsavedSceneChanges();
    const flushed = await flushSceneAutosave();
    // A change made while the autosave ran is not in it: look again afterwards.
    const unsavedAfter = hasUnsavedSceneChanges();
    const nowUnsaved = unsavedBefore || unsavedAfter;
    const changedDuringFlush = !unsavedBefore && unsavedAfter;
    setHeadlessRunning(await isHeadlessRunning());
    setBusy(false);
    // Unsaved work (or an unknown state) needs a fresh "yes" here; a failed
    // recovery autosave is named explicitly instead of being swallowed.
    const newlyFailed = !flushed && !autosaveFailed;
    if (nowUnsaved && (!acceptLoss || newlyFailed || changedDuringFlush)) {
      setUnsaved(true);
      setAutosaveFailed(!flushed);
      // The consent was given without knowing the autosave failed, or before the
      // latest change: ask again.
      if (newlyFailed || changedDuringFlush) setAcceptLoss(false);
      return;
    }
    onInstall(s.info);
  };

  const needsConsent = unsaved;
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-4 py-10 text-center">
      <CenterIcon tone="var(--success)"><Check className="h-6 w-6" /></CenterIcon>
      <span className="block text-lg font-bold" style={{ color: 'var(--text-strong)' }}>
        {formatUpdateReadyToInstall(s.info.version, _)}
      </span>
      <span className="block text-sm max-w-md" style={{ color: 'var(--text-muted)' }}>
        <Trans>Download complete, signature OK. When you continue, RayCraft closes and the installer opens.</Trans>
      </span>
      {headlessRunning && (
        <div data-testid="update-headless-running" className="rounded-md border px-3 py-2.5 flex gap-2.5 text-left text-xs max-w-md" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}>
          <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" style={{ color: 'var(--warning, var(--accent))' }} />
          <p>
            <Trans>The RayCraft MCP server or API is running (for example because Claude Desktop is open). The installer asks whether to end it. If it keeps running, it stays on the old version until its program (for example Claude Desktop) is restarted. Cancelling the installer leaves the current version unchanged.</Trans>
          </p>
        </div>
      )}
      {needsConsent && (
        <div className="rounded-md border px-3 py-2.5 flex gap-2.5 text-left text-xs max-w-md" style={{ borderColor: 'color-mix(in srgb, var(--danger), var(--border-subtle) 40%)', background: 'color-mix(in srgb, var(--danger), var(--surface-1) 90%)' }}>
          <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" style={{ color: 'var(--danger)' }} />
          <div className="space-y-2">
            {unsaved && (
              <p style={{ color: 'var(--text-strong)', fontWeight: 600 }}>
                <Trans>The open scene has unsaved changes.</Trans>
              </p>
            )}
            {autosaveFailed && (
              <p style={{ color: 'var(--text-strong)', fontWeight: 600 }}>
                <Trans>The recovery autosave could not be written.</Trans>
              </p>
            )}
            <p>
              <Trans>Cancel and save the scene first. If you continue, changes that are not saved may be lost.</Trans>
            </p>
            <label className="flex items-center gap-2 cursor-pointer">
              <input type="checkbox" checked={acceptLoss} onChange={(e) => setAcceptLoss(e.target.checked)} />
              <span><Trans>Continue without saving</Trans></span>
            </label>
          </div>
        </div>
      )}
      <div className="flex gap-2">
        <Button variant="secondary" size="md" onClick={() => onCancel(s.info)} disabled={busy}>
          <Trans>Cancel</Trans>
        </Button>
        <Button variant="tinted-accent" size="md" onClick={() => { void install(); }} disabled={busy || (needsConsent && !acceptLoss)}>
          <Trans>Close RayCraft and install</Trans>
        </Button>
      </div>
    </div>
  );
}

function InstallingState() {
  return (
    <div className="flex flex-col items-center justify-center gap-4 py-16">
      <div className="flex flex-col items-center gap-3 text-center">
        <CenterIcon tone="var(--accent)"><Spinner size="xl" /></CenterIcon>
        <span className="min-w-0">
          <span className="block text-lg font-bold" style={{ color: 'var(--text-strong)' }}>
            <Trans>Signature OK – starting the installer…</Trans>
          </span>
          <span className="block text-sm mt-1.5 font-medium" style={{ color: 'var(--text-muted)' }}>
            <Trans>RayCraft closes now. Follow the steps in the installer window.</Trans>
          </span>
        </span>
      </div>
    </div>
  );
}

function InstalledState() {
  return (
    <div className="w-full rounded-md border p-2.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-0)' }}>
      <span className="block text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
        <Trans>Update installed. RayCraft will restart.</Trans>
      </span>
    </div>
  );
}

function ExternalState() {
  return (
    <div className="w-full rounded-md border p-2.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-0)' }}>
      <div className="flex items-center gap-2.5">
        <Package className="h-4 w-4 shrink-0" style={{ color: 'var(--accent)' }} />
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Trans>Updates outside the app</Trans>
          </span>
          <span className="block text-xs mt-0.5" style={{ color: 'var(--text-muted)' }}>
            <Trans>On Linux, RayCraft is not updated in-app. New versions are on the release page.</Trans>
          </span>
        </span>
        <button
          type="button"
          onClick={() => void openExternal(RAYCRAFT_RELEASES_URL)}
          className="inline-flex shrink-0 items-center gap-1.5 rounded-md border px-2.5 py-1.5 text-xs"
          style={{ color: 'var(--text-muted)', borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
        >
          <ExternalLink className="h-3.5 w-3.5" />
          <Trans>Releases</Trans>
        </button>
      </div>
    </div>
  );
}

function ErrorState({ kind, message, onRetry }: { kind: string; message: string; onRetry: () => void }) {
  const { _ } = useLingui();
  return (
    <div
      className="w-full rounded-md border p-2.5"
      style={{
        borderColor: 'color-mix(in srgb, #b91c1c, var(--border-subtle) 50%)',
        background: 'color-mix(in srgb, #b91c1c, var(--surface-0) 92%)',
      }}
    >
      <div className="flex items-center gap-2.5">
        <CloudOff className="h-4 w-4 shrink-0" style={{ color: '#ef4444' }} />
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            {describeUpdateError(kind, _)}
          </span>
          {/* The backend detail is English technical text: keep it out of the
              translated message, available on demand for bug reports. */}
          {message && (
            <details className="mt-0.5 text-[11px]" style={{ color: 'var(--text-muted)' }}>
              <summary className="cursor-pointer select-none"><Trans>Technical details</Trans></summary>
              <span className="block break-all" lang="en">{message}</span>
            </details>
          )}
        </span>
        <button
          type="button"
          onClick={onRetry}
          className="inline-flex items-center gap-1 rounded-md border px-2 py-1 text-[11px]"
          style={{ color: 'var(--text-muted)', borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
        >
          <RotateCcw className="h-3 w-3" />
          <Trans>Retry</Trans>
        </button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// Main component
// ---------------------------------------------------------------------------

interface UpdateCheckerSectionProps {
  className?: string;
}

export function UpdateCheckerSection({ className = '' }: UpdateCheckerSectionProps) {
  const { state, checkForUpdates, downloadUpdate, installUpdate, cancelInstall, autoCheckEnabled } = useUpdateChecker();

  // Dev shortcut: Ctrl+Shift+U offers a same-version reinstall (never a downgrade).
  React.useEffect(() => {
    const handleKeyDown = (e: CustomEvent) => {
      const detail = e.detail as { key?: unknown; ctrlKey?: unknown; shiftKey?: unknown } | null;
      if (!detail || detail.ctrlKey !== true || detail.shiftKey !== true) return;
      if (typeof detail.key !== 'string' || detail.key.toLowerCase() !== 'u') return;
      enableAllowSameVersionForSession();
      void checkForUpdates();
    };
    window.addEventListener('app-hotkey-keydown', handleKeyDown as unknown as EventListener);
    return () => window.removeEventListener('app-hotkey-keydown', handleKeyDown as unknown as EventListener);
  }, [checkForUpdates]);

  // Opening the tab reads the feed only when the automatic check is on.
  React.useEffect(() => {
    if (autoCheckEnabled) void checkForUpdates();
  }, [autoCheckEnabled, checkForUpdates]);

  return (
    <div className={className}>
      {state.status === 'external' && <ExternalState />}
      {state.status === 'idle' && <IdleState onCheck={checkForUpdates} />}
      {state.status === 'checking' && <CheckingState />}
      {state.status === 'up-to-date' && <UpToDateState onCheck={checkForUpdates} />}
      {state.status === 'available' && (
        <AvailableState state={state} onDownload={(info) => { void downloadUpdate(info); }} onCheck={checkForUpdates} />
      )}
      {state.status === 'downloading' && <DownloadingState state={state} />}
      {state.status === 'ready' && (
        <ReadyState state={state} onInstall={(info) => { void installUpdate(info); }} onCancel={(info) => { void cancelInstall(info); }} />
      )}
      {state.status === 'installing' && <InstallingState />}
      {state.status === 'installed' && <InstalledState />}
      {state.status === 'error' && <ErrorState kind={state.kind} message={state.message} onRetry={checkForUpdates} />}
    </div>
  );
}
