import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';

import { PluginSceneLossDialog } from '@/components/settings/SideloadedPluginDialogs';
import { renderWithProviders } from '@/utils/__tests__/helpers/renderDom';

function buttonByText(text: string): HTMLButtonElement {
  const button = Array.from(document.body.querySelectorAll('button'))
    .find((candidate) => candidate.textContent?.trim() === text);
  assert.ok(button, `button "${text}" not found`);
  return button as HTMLButtonElement;
}

async function click(button: HTMLElement) {
  await act(async () => { button.click(); });
}

test('scene-loss warning: Cancel is the default and continues nothing', async () => {
  const log: string[] = [];
  const tree = await renderWithProviders(
    <PluginSceneLossDialog reason="not-written" onCancel={() => log.push('cancel')} onContinue={() => log.push('continue')} />,
  );
  assert.ok(document.body.textContent?.includes('Unsaved changes to the current scene will be lost.'));
  assert.ok(document.body.textContent?.includes('autosave is turned off or writing failed'));
  assert.equal(document.activeElement, buttonByText('Cancel'), 'Cancel is the default');
  await click(buttonByText('Cancel'));
  assert.deepEqual(log, ['cancel']);
  await tree.unmount();
});

test('scene-loss warning: Continue anyway goes ahead', async () => {
  const log: string[] = [];
  const tree = await renderWithProviders(
    <PluginSceneLossDialog reason="recovery-prompt-off" onCancel={() => log.push('cancel')} onContinue={() => log.push('continue')} />,
  );
  assert.ok(document.body.textContent?.includes('restore prompt is turned off'));
  await click(buttonByText('Continue anyway'));
  assert.deepEqual(log, ['continue']);
  await tree.unmount();
});

test('scene-loss warning stays closed without a reason', async () => {
  const tree = await renderWithProviders(
    <PluginSceneLossDialog reason={null} onCancel={() => {}} onContinue={() => {}} />,
  );
  assert.ok(!document.body.textContent?.includes('Continue anyway'));
  await tree.unmount();
});
