'use client';

import { useCallback, useEffect, useState } from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import {
  AUTO_CHECK_EVENT,
  fetchUpdateInfo,
  getUpdateChannel,
  isAutoCheckEnabled,
  updatesAreExternal,
  type UpdateInfo,
} from '@/features/updater/updateBridge';
import { openSettingsModal } from '@/components/settings/settingsModalEvents';
import { pushSystemNotification, dismissSystemNotification } from '@/features/notifications/systemNotificationStore';
import { formatUpdateReleaseLine, formatUpdateVersionChip } from '@/features/updater/updaterMessages';

const STARTUP_CHECK_DELAY_MS = 5_000;
const RE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;
const STORAGE_KEY_SUPPRESSED = 'dragonfruit-update-suppressed-version';

function isSettingsOpen(): boolean {
  try {
    return !!document.querySelector('div.fixed.inset-0.z-\\[50\\] h2');
  } catch {
    return false;
  }
}

/**
 * Background check (only when "check automatically" is on). It only reads the
 * feed; when a newer version exists it shows a notification whose button opens
 * Settings → Updates. Nothing is downloaded or installed from here.
 */
export function GlobalUpdateIndicator() {
  const { _, i18n } = useLingui();
  const [available, setAvailable] = useState<UpdateInfo | null>(null);
  const [autoCheck, setAutoCheck] = useState<boolean>(() => isAutoCheckEnabled());

  useEffect(() => {
    const onChange = () => setAutoCheck(isAutoCheckEnabled());
    window.addEventListener(AUTO_CHECK_EVENT, onChange);
    return () => window.removeEventListener(AUTO_CHECK_EVENT, onChange);
  }, []);

  useEffect(() => {
    if (updatesAreExternal() || !autoCheck) return;
    let cancelled = false;
    const runCheck = async () => {
      if (!isAutoCheckEnabled()) return;
      try {
        const channel = await getUpdateChannel();
        const info = await fetchUpdateInfo(channel, false);
        if (cancelled || !info) return;
        let suppressed: string | null = null;
        try {
          suppressed = window.localStorage.getItem(STORAGE_KEY_SUPPRESSED);
        } catch {
          // ignore
        }
        if (suppressed !== info.version && !isSettingsOpen()) setAvailable(info);
      } catch (err) {
        // Background: no popup when offline. Settings → Updates shows the reason.
        console.warn('[updater] background check failed:', err);
      }
    };
    const startupTimer = setTimeout(() => void runCheck(), STARTUP_CHECK_DELAY_MS);
    const interval = setInterval(() => void runCheck(), RE_CHECK_INTERVAL_MS);
    return () => {
      cancelled = true;
      clearTimeout(startupTimer);
      clearInterval(interval);
    };
  }, [autoCheck]);

  const handleClose = useCallback(() => setAvailable(null), []);

  const handleRemindLater = useCallback(() => {
    if (available) {
      try {
        window.localStorage.setItem(STORAGE_KEY_SUPPRESSED, available.version);
      } catch {
        // ignore
      }
    }
    setAvailable(null);
  }, [available]);

  useEffect(() => {
    if (!available) {
      dismissSystemNotification('update-available');
      return;
    }
    const parsedDate = available.date ? new Date(available.date) : null;
    const releaseDate = parsedDate && !Number.isNaN(parsedDate.getTime())
      ? parsedDate.toLocaleDateString(i18n.locale, { year: 'numeric', month: 'long', day: 'numeric' })
      : null;
    pushSystemNotification({
      id: 'update-available',
      title: _(msg`Update Available!`),
      subtitle: releaseDate ? formatUpdateReleaseLine(releaseDate, _) : undefined,
      tone: 'accent-secondary',
      hideIcon: true,
      versionChip: formatUpdateVersionChip(available.version, _),
      expiryMs: 30_000,
      onClose: handleClose,
      actions: [
        { label: _(msg`Remind me later`), variant: 'secondary', onClick: handleRemindLater },
        { label: _(msg`View in Settings`), variant: 'accent-secondary', onClick: () => { openSettingsModal('updates'); handleClose(); } },
      ],
    });
  }, [available, i18n, _, handleClose, handleRemindLater]);

  return null;
}
