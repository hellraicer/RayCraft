'use client';

import { useCallback, useEffect, useState } from 'react';
import { useIsLinux } from '@/hooks/usePlatform';
import { isAllowSameVersionEnabled } from '@/features/updater/debugForceSession';
import {
  AUTO_CHECK_EVENT,
  fetchUpdateInfo,
  downloadAndInstall,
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

  const handleDownloadAndInstall = useCallback(async () => {
    setState({ status: 'downloading', progress: { contentLength: 0, downloaded: 0 } });
    try {
      await downloadAndInstall(
        (progress) => setState({ status: 'downloading', progress }),
        () => setState({ status: 'installing' }),
      );
      setState({ status: 'installed' });
    } catch (err) {
      const e = parseUpdaterError(err);
      setState({ status: 'error', kind: e.kind, message: e.detail });
    }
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
    downloadAndInstall: handleDownloadAndInstall,
    dismiss: handleDismiss,
  };
}
