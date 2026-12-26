'use client';

import React from 'react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { UpdateCheckerSection } from '@/features/updater/UpdateCheckerSection';
import { AUTO_CHECK_EVENT, isAutoCheckEnabled, setAutoCheckEnabled } from '@/features/updater/updateBridge';
import type { UpdateChannel } from '@/features/updater/updateBridge';
import { Toggle } from '@/components/atoms';

interface UpdatesSettingsTabProps {
  /** Kept for SettingsModal; RayCraft has one feed that includes betas. */
  channel: UpdateChannel;
  onChannelChange: (channel: UpdateChannel) => void;
}

export function UpdatesSettingsTab(_props: UpdatesSettingsTabProps) {
  const { _ } = useLingui();
  const [autoCheck, setAutoCheck] = React.useState<boolean>(() => isAutoCheckEnabled());

  React.useEffect(() => {
    const onChange = () => setAutoCheck(isAutoCheckEnabled());
    window.addEventListener(AUTO_CHECK_EVENT, onChange);
    return () => window.removeEventListener(AUTO_CHECK_EVENT, onChange);
  }, []);

  return (
    <div className="flex h-full min-h-0 flex-col space-y-3">
      <section
        className="flex items-center gap-3 rounded-lg border p-3"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-semibold" style={{ color: 'var(--text-strong)' }}>
            <Trans>Check for updates automatically</Trans>
          </span>
          <span className="block text-xs mt-0.5" style={{ color: 'var(--text-muted)' }}>
            <Trans>At start and every few hours RayCraft reads its update feed on GitHub. It only shows a notice; downloading and installing always need your confirmation.</Trans>
          </span>
        </span>
        <Toggle
          checked={autoCheck}
          onChange={(next) => {
            setAutoCheckEnabled(next);
            setAutoCheck(next);
          }}
          label={_(msg`Check for updates automatically`)}
        />
      </section>
      <section
        className="relative flex min-h-0 flex-1 flex-col rounded-lg border p-3"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        <div className="flex min-h-0 flex-1 flex-col">
          <UpdateCheckerSection className="flex min-h-0 flex-1 flex-col" />
        </div>
      </section>
    </div>
  );
}
