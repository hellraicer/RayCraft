import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';

import {
  describeSideloadError,
  SideloadDowngradeDialog,
  SideloadRemoveDialog,
} from '@/components/settings/SideloadedPluginDialogs';
import { startablePlugins, type InstalledSideloadedPlugin } from '@/features/plugins/sideloadedPlugins';
import { renderWithProviders } from '@/utils/__tests__/helpers/renderDom';

function plugin(id: string, extra: Partial<InstalledSideloadedPlugin> = {}): InstalledSideloadedPlugin {
  return {
    manifest: {
      formatVersion: 1,
      id,
      name: `Plugin ${id}`,
      version: '1.0.0',
      vendor: { name: 'Vendor' },
      minAppVersion: '0.4.0',
      capabilities: ['networkOperations'],
      entry: { kind: 'process', proto: 2, transport: 'pipe' },
      publisher: { key: 'k' },
      payload: { sha256: 'x', bytes: 1 },
      formats: [],
    },
    publisherFingerprint: 'ab',
    importedAt: '2026-12-28T00:00:00Z',
    sealed: false,
    ...extra,
  };
}

function buttonByText(text: string): HTMLButtonElement {
  const button = Array.from(document.body.querySelectorAll('button'))
    .find((candidate) => candidate.textContent?.trim() === text);
  assert.ok(button, `button "${text}" not found`);
  return button as HTMLButtonElement;
}

async function click(button: HTMLElement) {
  await act(async () => { button.click(); });
}

test('removing a plugin without data asks nothing about data', async () => {
  const calls: boolean[] = [];
  const tree = await renderWithProviders(
    <SideloadRemoveDialog plugin={plugin('no.data')} onCancel={() => {}} onConfirm={(d) => calls.push(d)} />,
  );
  assert.equal(document.body.querySelector('[role="group"][aria-label="Plugin data"]'), null);
  assert.ok(!document.body.textContent?.includes('Keep data'));
  await click(buttonByText('Remove plugin'));
  assert.deepEqual(calls, [false]);
  await tree.unmount();
});

test('removing a plugin with data keeps it by default and deletes it only when chosen', async () => {
  const calls: boolean[] = [];
  const tree = await renderWithProviders(
    <SideloadRemoveDialog plugin={plugin('with.data', { hasData: true })} onCancel={() => {}} onConfirm={(d) => calls.push(d)} />,
  );
  assert.ok(document.body.querySelector('[role="group"][aria-label="Plugin data"]'));
  assert.equal(buttonByText('Keep data').getAttribute('aria-pressed'), 'true');
  assert.equal(buttonByText('Delete data too').getAttribute('aria-pressed'), 'false');
  await click(buttonByText('Remove plugin'));
  await click(buttonByText('Delete data too'));
  assert.equal(buttonByText('Delete data too').getAttribute('aria-pressed'), 'true');
  await click(buttonByText('Remove plugin'));
  assert.deepEqual(calls, [false, true]);
  await tree.unmount();
});

test('the downgrade question names both versions and focuses Cancel', async () => {
  let cancelled = 0;
  let continued = 0;
  const tree = await renderWithProviders(
    <SideloadDowngradeDialog
      pending={{ name: 'Echo', installedVersion: '1.2.0', version: '1.0.0' }}
      onCancel={() => { cancelled += 1; }}
      onContinue={() => { continued += 1; }}
    />,
  );
  const text = document.body.textContent ?? '';
  assert.ok(text.includes('1.2.0') && text.includes('1.0.0'), text);
  assert.equal(document.activeElement, buttonByText('Cancel'), 'Cancel is the default');
  await click(buttonByText('Cancel'));
  await click(buttonByText('Install older version'));
  assert.deepEqual([cancelled, continued], [1, 1]);
  await tree.unmount();
});

test('a disabled plugin registers nothing and its reason reads clearly', () => {
  const disabled = plugin('old.proto', { disabledReason: 'Unsupported: protocol 1 (this build speaks protocol 2)' });
  const fine = plugin('fine.proto');
  assert.deepEqual(startablePlugins([disabled, fine]).map((p) => p.manifest.id), ['fine.proto']);

  const protocol = describeSideloadError(disabled.disabledReason ?? '');
  assert.ok(protocol && String(protocol.values?.proto) === '1' && String(protocol.values?.known) === '2', JSON.stringify(protocol));
  const capability = describeSideloadError("Unsupported capability 'meshRead': this RayCraft build does not know it");
  assert.equal(capability?.values?.name, 'meshRead');
  assert.equal(describeSideloadError('Manifest signature does not verify'), null);
});
