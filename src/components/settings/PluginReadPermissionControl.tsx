'use client';

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import { Trans } from '@lingui/react/macro';
import { Toggle } from '@/components/atoms';
import {
  getPluginReadPermission,
  setPluginReadPermission,
  type PluginReadPermission,
} from '@/features/plugins/sideloadedPlugins';

/*
 * The per-plugin "May read the scene" switch. Off until the user turns it on;
 * the host stores it outside the plugin folder and checks it before every read.
 * Interpolating messages stay at module scope (React Compiler, catalog ids).
 */

const switchLabel = (pluginName: string) => msg`${pluginName} may read the scene`;
const failedMessage = (detail: string) => msg`The setting could not be changed: ${detail}`;

export type ReadPermissionApi = {
  get: (pluginId: string) => Promise<PluginReadPermission>;
  set: (pluginId: string, granted: boolean) => Promise<PluginReadPermission>;
};

const hostApi: ReadPermissionApi = { get: getPluginReadPermission, set: setPluginReadPermission };

/** The honest part, shown with the switch and on import. */
export function ReadPermissionExplanation() {
  return (
    <Trans>This switch only controls what RayCraft hands out: a description of the scene (models, positions, plates, printer and resin settings), never file paths or printer network access. It is not a sandbox. A plugin is a normal program with your user rights and can read your files without asking RayCraft.</Trans>
  );
}

export function PluginReadPermissionControl({
  pluginId,
  pluginName,
  api = hostApi,
}: {
  pluginId: string;
  pluginName: string;
  api?: ReadPermissionApi;
}) {
  const { _ } = useLingui();
  const [permission, setPermission] = React.useState<PluginReadPermission | null>(null);
  const [busy, setBusy] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);

  React.useEffect(() => {
    let live = true;
    api.get(pluginId).then((value) => { if (live) setPermission(value); }).catch(() => { if (live) setPermission(null); });
    return () => { live = false; };
  }, [api, pluginId]);

  if (!permission || permission.capabilities.length === 0) return null;

  const change = (granted: boolean) => {
    setBusy(true);
    setError(null);
    // Promise chain, not try/finally: the React Compiler skips components with a finally.
    void api.set(pluginId, granted)
      .then((next) => setPermission(next), (problem: unknown) => setError(String(problem)))
      .then(() => setBusy(false));
  };

  return (
    <div className="mt-1.5 rounded-md border px-2 py-1.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}>
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium" style={{ color: 'var(--text-strong)' }}><Trans>May read the scene</Trans></span>
        <Toggle
          size="sm"
          checked={permission.granted}
          disabled={busy || !permission.applicable}
          className={!permission.applicable ? 'opacity-50 cursor-not-allowed' : undefined}
          label={_(switchLabel(pluginName))}
          onChange={change}
        />
      </div>
      <p className="mt-1 text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }}>
        <ReadPermissionExplanation />
      </p>
      {!permission.applicable && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#fca5a5' }}>
          <Trans>This plugin cannot read the scene with this RayCraft version, so the switch stays off.</Trans>
        </p>
      )}
      {permission.revokedBecause === 'keyChanged' && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#d97706' }}>
          <Trans>Turned off because the plugin is now signed with a different key.</Trans>
        </p>
      )}
      {permission.revokedBecause === 'newCapability' && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#d97706' }}>
          <Trans>Turned off because an update asks for more access than you allowed.</Trans>
        </p>
      )}
      {error && <p className="mt-1 text-[11px]" style={{ color: '#fca5a5' }}>{_(failedMessage(error))}</p>}
    </div>
  );
}
