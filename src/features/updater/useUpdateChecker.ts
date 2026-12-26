'use client';

import { useCallback, useEffect, useState } from 'react';
import { useIsLinux } from '@/hooks/usePlatform';
import { isAllowSameVersionEnabled } from '@/features/updater/debugForceSession';
import {
  AUTO_CHECK_EVENT,
  fetchUpdateInfo,
  discardDownloadedUpdate,
  downloadUpdate,
  installDownloadedUpdate,
  getUpdateChannel,
  getUpdaterStatus,
  isAutoCheckEnabled,
  parseUpdaterError,
  setAutoCheckEnabled as persistAutoCheck,
  type UpdateErrorKind,
  type UpdateInfo,
  type UpdaterStatus,
  type DownloadProgress,
  type UpdateChannel,
} from '@/features/updater/updateBridge';

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export type UpdateState =
  | { status: 'idle' }
  | { status: 'checking' }
  | { status: 'available'; info: UpdateInfo }
  | { status: 'up-to-date' }
  | { status: 'error'; kind: UpdateErrorKind; message: string }
  | { status: 'downloading'; progress: DownloadProgress }
  /** Downloaded and verified; the installer starts only after a last confirmation. */
  | { status: 'ready'; info: UpdateInfo }
  | { status: 'installing' }
  | { status: 'installed' }
  | { status: 'external' };

const EXTERNAL_STATE: UpdateState = { status: 'external' };

/**
 * State for the Updates tab. Opening the tab checks the feed only when the
 * automatic check is on; the "Check" button always works. Installing needs the
 * confirmation dialog in `UpdateCheckerSection`.
 */
export function useUpdateChecker() {
  const [internalState, setState] = useState<UpdateState>({ status: 'idle' });
  const [autoCheckEnabled, setAutoCheckState] = useState<boolean>(() => isAutoCheckEnabled());
  const [status, setStatus] = useState<UpdaterStatus | null>(null);
  const isExternal = useIsLinux();
  const [channel, setChannel] = useState<UpdateChannel>('stable');

  useEffect(() => {
    void getUpdaterStatus().then(setStatus);
    void getUpdateChannel().then(setChannel);
  }, []);

  useEffect(() => {
    const onChange = () => setAutoCheckState(isAutoCheckEnabled());
    window.addEventListener(AUTO_CHECK_EVENT, onChange);
    return () => window.removeEventListener(AUTO_CHECK_EVENT, onChange);
  }, []);

  const setAutoCheckEnabled = useCallback((enabled: boolean) => {
    persistAutoCheck(enabled);
    setAutoCheckState(enabled);
  }, []);

  const state = isExternal ? EXTERNAL_STATE : internalState;

  const handleCheck = useCallback(async () => {
    if (isExternal) return;
    setState({ status: 'checking' });
    try {
      const info = await fetchUpdateInfo(channel, isAllowSameVersionEnabled());
      setState(info ? { status: 'available', info } : { status: 'up-to-date' });
    } catch (err) {
      const e = parseUpdaterError(err);
      setState({ status: 'error', kind: e.kind, message: e.detail });
    }
  }, [channel, isExternal]);

  // Download exactly the confirmed update. A different update in the backend
  // (newer check) is refused there; then show the current one and ask again.
  const handleDownload = useCallback(async (info: UpdateInfo) => {
    setState({ status: 'downloading', progress: { contentLength: 0, downloaded: 0 } });
    try {
      await downloadUpdate(info.confirmToken, (progress) => setState({ status: 'downloading', progress }));
      setState({ status: 'ready', info });
    } catch (err) {
      const e = parseUpdaterError(err);
      if (e.kind === 'update-changed') {
        await handleCheck();
        return;
      }
      setState({ status: 'error', kind: e.kind, message: e.detail });
    }
  }, [handleCheck]);

  const handleInstall = useCallback(async (info: UpdateInfo) => {
    setState({ status: 'installing' });
    try {
      await installDownloadedUpdate(info.confirmToken);
      setState({ status: 'installed' });
    } catch (err) {
      const e = parseUpdaterError(err);
      setState({ status: 'error', kind: e.kind, message: e.detail });
    }
  }, []);

  const handleCancelInstall = useCallback(async (info: UpdateInfo) => {
    await discardDownloadedUpdate();
    setState({ status: 'available', info });
  }, []);

  const handleDismiss = useCallback(() => {
    setState({ status: 'idle' });
  }, []);

  return {
    state,
    status,
    autoCheckEnabled,
    setAutoCheckEnabled,
    channel,
    setChannel,
    checkForUpdates: handleCheck,
    downloadUpdate: handleDownload,
    installUpdate: handleInstall,
    cancelInstall: handleCancelInstall,
    dismiss: handleDismiss,
  };
}
