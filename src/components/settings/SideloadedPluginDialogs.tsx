'use client';

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Trans } from '@lingui/react/macro';
import { AlertTriangle, PackagePlus, Trash2 } from 'lucide-react';
import { Button, SegmentedControl } from '@/components/atoms';
import { StructuredDialogModal } from '@/components/ui/StructuredDialogModal';
import type { InstalledSideloadedPlugin } from '@/features/plugins/sideloadedPlugins';
import type { PluginChangeSceneState } from '@/features/plugins/pluginReloadSceneGuard';

/*
 * Dialogs for sideloaded packages that the plugin data dir and the downgrade
 * check added. Interpolating messages stay at module scope: React Compiler can
 * rename locals inside a component out from under the catalog id.
 */

const unknownCapabilityMessage = (name: string) =>
  msg`This package needs the capability "${name}", which this RayCraft version does not know. Install a newer RayCraft to use it.`;
const protocolMessage = (proto: string, known: string) =>
  msg`This package uses plugin protocol ${proto}, but this RayCraft version supports protocol ${known}. Ask the vendor for a matching package or use a matching RayCraft version.`;
const hostApiMessage = (needed: string, served: string) =>
  msg`This package needs host interface ${needed}, but this RayCraft version offers up to ${served}. Install a newer RayCraft to use it.`;
const dataErrorMessage = (detail: string) =>
  msg`The plugin was removed, but its data could not be deleted and is still there: ${detail}`;
const downgradeVersionsMessage = (installed: string, next: string) =>
  msg`Installed: ${installed} · This package: ${next}`;

/**
 * A readable explanation for the host's unknown-capability and protocol
 * errors, or `null` to show the host's text as it is.
 */
export function describeSideloadError(text: string): MessageDescriptor | null {
  const capability = /Unsupported capability '([^']+)'/.exec(text);
  if (capability) return unknownCapabilityMessage(capability[1]);
  // Installed folders with a capability this build does not know (`plugin_sideload.rs`).
  const installedCapability = /unknown capability '([^']+)'/.exec(text);
  if (installedCapability) return unknownCapabilityMessage(installedCapability[1]);
  const hostApi = /hostApi (\d+) \(this RayCraft serves up to (\d+)\)/.exec(text);
  if (hostApi) return hostApiMessage(hostApi[1], hostApi[2]);
  const protocol = /protocol (\d+) \(this build speaks protocol ([^)]+)\)/.exec(text);
  if (protocol) return protocolMessage(protocol[1], protocol[2]);
  return null;
}

/** The plugin's data dir after removal could not be deleted. */
export function describeDataError(detail: string): MessageDescriptor {
  return dataErrorMessage(detail);
}

type DataChoice = 'keep' | 'delete';

/**
 * Confirms removing a sideloaded plugin. Only when the plugin has stored data
 * does it ask what happens to it, and keeping it is the default.
 */
export function SideloadRemoveDialog({ plugin, onCancel, onConfirm }: {
  plugin: InstalledSideloadedPlugin | null;
  onCancel: () => void;
  onConfirm: (deleteData: boolean) => void;
}) {
  const { _ } = useLingui();
  const [choice, setChoice] = React.useState<DataChoice>('keep');
  const pluginId = plugin?.manifest.id ?? null;
  // Every new removal starts from "keep".
  React.useEffect(() => {
    setChoice('keep');
  }, [pluginId]);
  const hasData = plugin?.hasData === true;

  return (
    <StructuredDialogModal
      open={plugin !== null}
      ariaLabel={_(msg`Remove sideloaded plugin`)}
      title={<Trans>Remove this plugin?</Trans>}
      subtitle={plugin?.manifest.name}
      icon={<Trash2 className="h-4 w-4" />}
      iconTone="danger"
      zIndexClassName="z-[130]"
      closeAriaLabel={_(msg`Close modal`)}
      onClose={onCancel}
      onBackdropClick={onCancel}
      actions={(
        <>
          <Button variant="secondary" onClick={onCancel}>
            <Trans>Cancel</Trans>
          </Button>
          <Button
            variant="tinted-danger"
            className="inline-flex items-center justify-center gap-1.5"
            onClick={() => onConfirm(hasData && choice === 'delete')}
          >
            <Trash2 className="h-3.5 w-3.5" />
            <Trans>Remove plugin</Trans>
          </Button>
        </>
      )}
    >
      <p className="text-sm leading-relaxed" style={{ color: 'var(--text-muted)' }}>
        <Trans>The package, its extracted payload and its stored key are deleted. Re-importing needs the passphrase again.</Trans>
      </p>
      {hasData && (
        <div className="space-y-2">
          <p className="text-sm leading-relaxed" style={{ color: 'var(--text-strong)' }}>
            <Trans>This plugin has stored its own data, for example settings or history. If you keep it, a later reinstall picks it up again.</Trans>
          </p>
          <SegmentedControl<DataChoice>
            label={_(msg`Plugin data`)}
            size="sm"
            value={choice}
            onChange={setChoice}
            options={[
              { value: 'keep', label: <Trans>Keep data</Trans> },
              { value: 'delete', label: <Trans>Delete data too</Trans> },
            ]}
          />
        </div>
      )}
    </StructuredDialogModal>
  );
}

const SCENE_RISK_REASON_MESSAGES: Record<SceneRiskReason, MessageDescriptor> = {
  'not-written': msg`The scene could not be autosaved: autosave is turned off or writing failed.`,
  'recovery-prompt-off': msg`The restore prompt is turned off in the autosave settings, so the scene would not be offered after the reload.`,
  'launched-with-file': msg`RayCraft was started with a scene file and opens that file again after the reload instead of offering the autosave.`,
};

export type SceneRiskReason = Extract<PluginChangeSceneState, { kind: 'unsaved' }>['reason'];

/**
 * Asked before a plugin import or removal when the open scene has unsaved
 * changes that could not be secured for the reload. Cancel is the default and
 * leaves the plugin unchanged.
 */
export function PluginSceneLossDialog({ reason, onCancel, onContinue }: {
  reason: SceneRiskReason | null;
  onCancel: () => void;
  onContinue: () => void;
}) {
  const { _ } = useLingui();
  return (
    <StructuredDialogModal
      open={reason !== null}
      ariaLabel={_(msg`Unsaved scene changes`)}
      title={<Trans>Unsaved scene changes will be lost</Trans>}
      icon={<AlertTriangle className="h-4 w-4" />}
      iconTone="warning"
      maxWidthClassName="max-w-md"
      zIndexClassName="z-[150]"
      closeAriaLabel={_(msg`Close modal`)}
      onClose={onCancel}
      onBackdropClick={onCancel}
      actionsClassName="grid grid-cols-[auto_minmax(0,1fr)] gap-2 pt-1"
      actions={(
        <>
          <Button variant="secondary" autoFocus onClick={onCancel}>
            <Trans>Cancel</Trans>
          </Button>
          <Button variant="tinted-warning" className="whitespace-nowrap" onClick={onContinue}>
            <Trans>Continue anyway</Trans>
          </Button>
        </>
      )}
    >
      <p className="text-sm leading-relaxed" style={{ color: 'var(--text-strong)' }}>
        <Trans>Changing plugins reloads RayCraft. Unsaved changes to the current scene will be lost.</Trans>
      </p>
      <p className="text-sm leading-relaxed" style={{ color: 'var(--text-muted)' }}>
        {reason ? _(SCENE_RISK_REASON_MESSAGES[reason]) : null}
      </p>
    </StructuredDialogModal>
  );
}

export type PendingDowngrade = {
  name: string;
  installedVersion: string;
  version: string;
};

/**
 * Asked before the import review when a package is older than the installed
 * one. Cancel is the default action and has the focus.
 */
export function SideloadDowngradeDialog({ pending, onCancel, onContinue }: {
  pending: PendingDowngrade | null;
  onCancel: () => void;
  onContinue: () => void;
}) {
  const { _ } = useLingui();
  return (
    <StructuredDialogModal
      open={pending !== null}
      ariaLabel={_(msg`Install an older version`)}
      title={<Trans>Install an older version?</Trans>}
      subtitle={pending?.name}
      icon={<AlertTriangle className="h-4 w-4" />}
      iconTone="warning"
      maxWidthClassName="max-w-md"
      zIndexClassName="z-[131]"
      closeAriaLabel={_(msg`Close modal`)}
      onClose={onCancel}
      onBackdropClick={onCancel}
      // Cancel at its own width, so a long label ("Ältere Version installieren") stays on one line.
      actionsClassName="grid grid-cols-[auto_minmax(0,1fr)] gap-2 pt-1"
      actions={(
        <>
          <Button variant="secondary" autoFocus onClick={onCancel}>
            <Trans>Cancel</Trans>
          </Button>
          <Button
            variant="tinted-warning"
            className="inline-flex items-center justify-center gap-1.5 whitespace-nowrap"
            onClick={onContinue}
          >
            <PackagePlus className="h-3.5 w-3.5" />
            <Trans>Install older version</Trans>
          </Button>
        </>
      )}
    >
      <p className="text-sm leading-relaxed" style={{ color: 'var(--text-strong)' }}>
        {pending ? _(downgradeVersionsMessage(pending.installedVersion, pending.version)) : null}
      </p>
      <p className="text-sm leading-relaxed" style={{ color: 'var(--text-muted)' }}>
        <Trans>This package is older than the installed plugin. Its stored data stays, but an older version may not be able to read it.</Trans>
      </p>
    </StructuredDialogModal>
  );
}
