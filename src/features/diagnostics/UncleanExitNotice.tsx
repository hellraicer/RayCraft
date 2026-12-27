'use client';

import { useEffect } from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { invoke } from '@tauri-apps/api/core';
import { openSettingsModal } from '@/components/settings/settingsModalEvents';
import { dismissSystemNotification, pushSystemNotification } from '@/features/notifications/systemNotificationStore';

const NOTICE_ID = 'unclean-exit';
const SHOW_DELAY_MS = 4_000;

/**
 * After a session that ended without a clean exit (crash, killed process),
 * shows one quiet notice pointing to the bug report in Settings → Logging. Rust
 * keeps the incident until the notice was shown once.
 */
export function UncleanExitNotice() {
  const { _ } = useLingui();

  useEffect(() => {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      invoke<string | null>('unclean_exit_notice')
        .then((started) => {
          if (cancelled || started === null) return;
          pushSystemNotification({
            id: NOTICE_ID,
            title: _(msg`RayCraft was not closed properly last time`),
            subtitle: _(msg`If something went wrong, you can create a bug report under Settings → Logging.`),
            tone: 'info',
            expiryMs: 20_000,
            dismissible: true,
            actions: [
              {
                label: _(msg`Open log settings`),
                variant: 'secondary',
                onClick: () => {
                  openSettingsModal('logging');
                  dismissSystemNotification(NOTICE_ID);
                },
              },
            ],
          });
          void invoke('ack_unclean_exit_notice').catch(() => {});
        })
        .catch(() => {});
    }, SHOW_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [_]);

  return null;
}
