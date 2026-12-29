import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';
import { PluginReadPermissionControl, ReadPermissionExplanation, type ReadPermissionApi } from '@/components/settings/PluginReadPermissionControl';
import { renderWithProviders } from '@/utils/__tests__/helpers/renderDom';
import { readPlugin } from './helpers/pluginAnalysisFakes';

for (const mode of ['scene', 'new', 'update']) {
  test('read notice ' + mode, async () => {
    const previous = readPlugin('reader');
    const info = readPlugin('reader');
    info.manifest.capabilities.push('meshRead');
    const tree = await renderWithProviders(mode === 'scene' ? <ReadPermissionExplanation /> :
      <ReadPermissionExplanation meshImport={{ ...info, replacesExisting: mode === 'update' }}
        previous={mode === 'update' ? previous : undefined} />);
    try {
      const text = document.body.textContent ?? '';
      if (mode === 'scene') {
        assert.match(text, /description of the scene/);
        assert.doesNotMatch(text, /model meshes/);
      } else {
        assert.match(text, /only control what RayCraft shares/);
        assert.match(text, mode === 'new' ? /both .* are off/ : /stays the same.*switch is off/);
      }
    } finally { await tree.unmount(); }
  });
}

test('mesh requires scene, follows withdrawal and stays off when scene returns', async () => {
  const grants = [false, false];
  const api = (i: number): ReadPermissionApi => ({
    get: async (pluginId) => ({ pluginId, applicable: true, capabilities: ['sceneRead', 'meshRead'], granted: grants[i] }),
    async set(pluginId, granted) {
      if (i === 1) assert.ok(grants[0]);
      grants[i] = granted;
      if (!grants[0]) grants[1] = false;
      return this.get(pluginId);
    },
  });
  const tree = await renderWithProviders(
    <PluginReadPermissionControl pluginId="reader" pluginName="Reader" api={api(0)} meshPermissionApi={api(1)} />,
  );
  try {
    const [scene, mesh] = tree.container.querySelectorAll<HTMLButtonElement>('[role="switch"]');
    const click = async (button: HTMLButtonElement) => { await act(async () => button.click()); };
    assert.ok(mesh.disabled);
    await click(mesh);
    assert.deepEqual(grants, [false, false]);
    await click(scene);
    assert.ok(!mesh.disabled);
    await click(mesh);
    assert.equal(mesh.getAttribute('aria-checked'), 'true');
    await click(scene);
    assert.ok(mesh.disabled);
    assert.equal(mesh.getAttribute('aria-checked'), 'false');
    assert.doesNotMatch(tree.container.textContent ?? '', /Turned off because/);
    await click(scene);
    assert.equal(mesh.getAttribute('aria-checked'), 'false');
    await click(mesh);
    await click(mesh);
    assert.deepEqual(grants, [true, false]);
  } finally { await tree.unmount(); }
});
