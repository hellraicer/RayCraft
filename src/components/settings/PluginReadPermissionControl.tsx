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
  type InstalledSideloadedPlugin,
  type SideloadedInspect,
} from '@/features/plugins/sideloadedPlugins';

/*
 * The per-plugin "May read the scene" switch. Off until the user turns it on;
 * the host stores it outside the plugin folder and checks it before every read.
 * Interpolating messages stay at module scope (React Compiler, catalog ids).
 */

const switchLabel = (pluginName: string) => msg`${pluginName} may read the scene`;
const meshLabel = (pluginName: string) => msg`${pluginName} may read model meshes`;
const failedMessage = (detail: string) => msg`The setting could not be changed: ${detail}`;

export type ReadPermissionApi = {
  get: (pluginId: string) => Promise<PluginReadPermission>;
  set: (pluginId: string, granted: boolean) => Promise<PluginReadPermission>;
};

const hostApi: ReadPermissionApi = { get: getPluginReadPermission, set: setPluginReadPermission };

/** The honest part, shown with the switch and on import. */
export function ReadPermissionExplanation({ meshImport, previous }: {
  meshImport?: SideloadedInspect;
  previous?: InstalledSideloadedPlugin;
} = {}) {
  if (meshImport) {
    const addsMesh = previous?.publisherFingerprint === meshImport.publisherFingerprint
      && previous.manifest.capabilities.includes('sceneRead') && !previous.manifest.capabilities.includes('meshRead');
    return (
      <>
        <p><Trans>This plugin asks to read model meshes. The switches only control what RayCraft shares. Plugins run with your user rights.</Trans></p>
        {!meshImport.replacesExisting ? (
          <p><Trans>After installation, both “May read the scene” and “May read model meshes” are off.</Trans></p>
        ) : addsMesh ? (
          <p><Trans>Your scene reading setting stays the same. The new “May read model meshes” switch is off.</Trans></p>
        ) : (
          <p><Trans>Check both read permissions in the plugin list after the update.</Trans></p>
        )}
      </>
    );
  }
  return (
    <Trans>This switch only controls what RayCraft hands out: a description of the scene (models, positions, plates, printer and resin settings), never file paths or printer network access. It is not a sandbox. A plugin is a normal program with your user rights and can read your files without asking RayCraft.</Trans>
  );
}

const meshApi: ReadPermissionApi = {
  get: (id) => getPluginReadPermission(id, 'meshRead'),
  set: (id, value) => setPluginReadPermission(id, value, 'meshRead'),
};

export function PluginReadPermissionControl({
  pluginId,
  pluginName,
  api = hostApi,
  meshPermissionApi = meshApi,
  onChanged,
}: {
  pluginId: string;
  pluginName: string;
  api?: ReadPermissionApi;
  meshPermissionApi?: ReadPermissionApi;
  /** Called after a switch was changed successfully (for example to refresh a status elsewhere). */
  onChanged?: () => void;
}) {
  const { _ } = useLingui();
  const [scene, setScene] = React.useState<PluginReadPermission | null>(null);
  const [meshPermission, setMeshPermission] = React.useState<PluginReadPermission | null>(null);
  const [busy, setBusy] = React.useState(false);
  const [error, setError] = React.useState<string | null>(null);

  React.useEffect(() => {
    let live = true;
    setScene(null);
    setMeshPermission(null);
    setError(null);
    api.get(pluginId).then(async (value) => {
      if (!live) return;
      const mesh = value.capabilities.includes('meshRead') ? await meshPermissionApi.get(pluginId) : null;
      if (live) {
        setScene(value);
        setMeshPermission(mesh && { ...mesh, granted: value.granted && mesh.granted });
      }
    }).catch((problem: unknown) => { if (live) setError(String(problem)); });
    return () => { live = false; };
  }, [api, meshPermissionApi, pluginId]);

  if (!scene || scene.capabilities.length === 0) return error ? <p>{_(failedMessage(error))}</p> : null;

  const change = (mesh: boolean, granted: boolean) => {
    if (busy || (mesh && !scene.granted)) return;
    setBusy(true);
    setError(null);
    void (mesh ? meshPermissionApi : api).set(pluginId, granted)
      .then((next) => {
        if (mesh) {
          setMeshPermission(next);
        } else {
          setScene(next);
          if (!next.granted) setMeshPermission((old) => old && { ...old, granted: false });
        }
        onChanged?.();
      }, (problem: unknown) => setError(String(problem)))
      .then(() => setBusy(false));
  };

  return (
    <>
      <PermissionSwitch pluginName={pluginName} permission={scene} mesh={false} disabled={busy}
        change={(value) => change(false, value)} />
      {meshPermission && scene.capabilities.includes('meshRead') && (
        <PermissionSwitch pluginName={pluginName} permission={meshPermission} mesh disabled={busy || !scene.granted}
          change={(value) => change(true, value)} />
      )}
      {error && <p className="mt-1 text-[11px]" style={{ color: '#fca5a5' }}>{_(failedMessage(error))}</p>}
    </>
  );
}

function PermissionSwitch({ pluginName, permission, mesh, disabled, change }: {
  pluginName: string;
  permission: PluginReadPermission;
  mesh: boolean;
  disabled: boolean;
  change: (value: boolean) => void;
}) {
  const { _ } = useLingui();
  return (
    <div className="mt-1.5 rounded-md border px-2 py-1.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}>
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-medium" style={{ color: 'var(--text-strong)' }}>{mesh ? <Trans>May read model meshes</Trans> : <Trans>May read the scene</Trans>}</span>
        <Toggle
          size="sm"
          checked={permission.granted}
          disabled={disabled || !permission.applicable}
          className={!permission.applicable ? 'opacity-50 cursor-not-allowed' : undefined}
          label={_(mesh ? meshLabel(pluginName) : switchLabel(pluginName))}
          onChange={change}
        />
      </div>
      <p className="mt-1 text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }}>
        {mesh ? <Trans>RayCraft can share model geometry when you enable this switch. This only controls what RayCraft shares.</Trans> : <ReadPermissionExplanation />}
      </p>
      {!mesh && !permission.applicable && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#fca5a5' }}>
          <Trans>This plugin cannot read the scene with this RayCraft version, so the switch stays off.</Trans>
        </p>
      )}
      {permission.revokedBecause === 'keyChanged' && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#d97706' }}>
          <Trans>Turned off because the plugin is now signed with a different key.</Trans>
        </p>
      )}
      {!mesh && permission.revokedBecause === 'newCapability' && (
        <p className="mt-1 text-[11px] leading-snug" style={{ color: '#d97706' }}>
          <Trans>Turned off because an update asks for more access than you allowed.</Trans>
        </p>
      )}
    </div>
  );
}
