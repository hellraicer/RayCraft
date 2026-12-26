import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';
import { HollowingPanel, type HollowingPanelState } from '../HollowingPanel';
import { renderWithProviders } from '@/utils/__tests__/helpers/renderDom';

const base: HollowingPanelState = {
  mode: 'cavity',
  voxelSizeMm: 0.65,
  shellThicknessMm: 2,
  infillMode: 'lattice',
  infillCellMm: 4.2426,
  infillBeamRadiusMm: 0.35,
  openFace: 'z_max',
};

const noop = () => {};

async function mount(state: HollowingPanelState, onStateChange: (next: HollowingPanelState) => void = noop) {
  return renderWithProviders(
    <HollowingPanel
      state={state}
      onStateChange={onStateChange}
      onReset={noop}
      onResetSettings={noop}
      onStartEdit={noop}
      onDoneEdit={noop}
      onClearEdit={noop}
      onApply={noop}
    />,
  );
}

const hiveSwitch = (container: HTMLElement) => {
  // i18n-ignore (selector for the source text)
  const toggle = container.querySelector('button[role="switch"][aria-label="Hive under wide ceilings"]');
  assert.ok(toggle, 'hive switch rendered');
  return toggle as HTMLButtonElement;
};

test('the hive switch is off by default and turns the hive on in the cavity mode', async () => {
  const changes: HollowingPanelState[] = [];
  const tree = await mount(base, (next) => changes.push(next));
  const toggle = hiveSwitch(tree.container);
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  assert.equal(toggle.disabled, false);
  assert.match(tree.container.textContent ?? '', /Needs more resin/);
  await act(async () => toggle.click());
  assert.equal(changes.at(-1)?.hiveEnabled, true);
  await tree.unmount();
});

test('with an open face the hive switch is locked off and says why', async () => {
  const tree = await mount({ ...base, mode: 'shell_open_face', hiveEnabled: true });
  const toggle = hiveSwitch(tree.container);
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  assert.equal(toggle.disabled, true);
  assert.match(tree.container.textContent ?? '', /not available with an open face/);
  await tree.unmount();
});
