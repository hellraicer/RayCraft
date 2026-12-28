import assert from 'node:assert/strict';
import test from 'node:test';
import React, { act } from 'react';

import { TopBar } from '@/components/layout/TopBar';
import { PluginAnalysisCard } from '@/components/controls/PluginAnalysisCard';
import { PreparePanelStack, type PreparePanelStackProps } from '@/components/organisms/panels/PreparePanelStack';
import { AnalysisPanelStack, type AnalysisPanelStackProps } from '@/components/organisms/panels/AnalysisPanelStack';
import { DEFAULT_VIEW3D_SETTINGS } from '@/components/settings/view3dPreferences';
import { JOB_PROGRESS_EVENT, JOB_RESULT_EVENT, PluginAnalysisStore } from '@/features/plugins/pluginAnalysis';
import { fakeHost, jobResult, readPlugin } from '@/features/plugins/__tests__/helpers/pluginAnalysisFakes';
import type { SupportMode } from '@/supports/types';
import { renderWithProviders, settle } from '@/utils/__tests__/helpers/renderDom';

/*
 * The "Plugin Analysis" card must be reachable through the mode switch the user
 * actually has: the workflow steps in the top bar. Beta.10 put it in the
 * Analysis stack, a mode no button opens.
 */

const noop = () => {};

/** Every mode the top bar's workflow buttons switch to, by clicking them. */
async function modesReachableFromTopBar(): Promise<SupportMode[]> {
  const reached: SupportMode[] = [];
  const props = new Proxy({
    meshColor: '#888888',
    configuredShaderType: 'standard',
    matcapVariant: 'default',
    flatUseVertexColors: false,
    ambientIntensity: 1,
    directionalIntensity: 1,
    materialRoughness: 0.5,
    bakedAoIntensity: 0,
    xrayOpacity: 0.5,
    heatmapMinAngle: 0,
    heatmapMaxAngle: 90,
    hoverTintStrength: 0.2,
    selectedTintStrength: 0.2,
    view3dSettings: DEFAULT_VIEW3D_SETTINGS,
    slicingThumbnailRenderSettings: {},
    mode: 'export',
    onModeChange: (next: SupportMode) => { reached.push(next); },
    hasModels: true,
    hasPrintingData: true,
    viewType: 'standard',
    overhangViewActive: false,
    heatmapColors: ['#0000ff', '#ff0000'],
  } as Record<string, unknown>, {
    // Every other callback is a no-op; optional flags stay undefined.
    get: (target, key) => (key in target ? target[key as string] : (typeof key === 'string' && key.startsWith('on') ? noop : undefined)),
  }) as unknown as React.ComponentProps<typeof TopBar>;
  const tree = await renderWithProviders(<TopBar {...props} />);
  const stepButtons = Array.from(tree.container.querySelectorAll('button'))
    .filter((button) => /^\s*(\d\s*)?(Prepare|Analysis|Analyze|Support|Export|Printing)\b/.test(button.textContent ?? ''));
  for (const button of stepButtons) {
    await act(async () => { button.click(); });
  }
  await tree.unmount();
  return [...new Set(reached)];
}

function containsCard(node: React.ReactNode): boolean {
  if (Array.isArray(node)) return node.some(containsCard);
  if (!React.isValidElement(node)) return false;
  if (node.type === PluginAnalysisCard) return true;
  return containsCard((node.props as { children?: React.ReactNode }).children);
}

function prepareStack(pluginAnalysisAvailable: boolean): React.ReactNode {
  const props = {
    scene: { selectedModelIds: [], models: [], geom: null },
    transformMgr: { transformMode: 'transform' },
    arrange: {},
    organicCut: {},
    showEmptySceneDialog: false,
    importOverlayState: { active: false },
    modelsPanelVisible: true,
    modelsPanelCollapsible: false,
    orientationPanel: null,
    pluginAnalysisAvailable,
  } as unknown as PreparePanelStackProps;
  return PreparePanelStack(props);
}

function analysisStack(): React.ReactNode {
  const props = {
    scene: { geom: null },
    slicing: { layerHeightMm: 0.05 },
    islands: { scanData: null, voxelEnabled: false, voxelShowTerritory: false },
    pluginAnalysisAvailable: true,
  } as unknown as AnalysisPanelStackProps;
  return AnalysisPanelStack(props);
}

/** The panel stack page.tsx shows for a mode (only the two that ever held the card). */
const STACK_WITH_PLUGIN: Partial<Record<SupportMode, () => React.ReactNode>> = {
  prepare: () => prepareStack(true),
  analysis: analysisStack,
};

test('the plugin analysis card is in a mode the top bar actually opens', async () => {
  const reachable = await modesReachableFromTopBar();
  assert.ok(reachable.includes('prepare'), `top bar reaches: ${reachable.join(', ')}`);
  const withCard = reachable.filter((mode) => {
    const stack = STACK_WITH_PLUGIN[mode];
    return stack ? containsCard(stack()) : false;
  });
  assert.deepEqual(withCard, ['prepare'], `modes with the card: ${withCard.join(', ') || 'none'} (reachable: ${reachable.join(', ')})`);
});

test('Prepare shows the card only with a reading plugin, and Analysis no longer holds a copy', () => {
  assert.equal(containsCard(prepareStack(true)), true);
  assert.equal(containsCard(prepareStack(false)), false);
  assert.equal(containsCard(analysisStack()), false);
});

test('a running job and its result survive leaving Prepare and coming back', async () => {
  const fake = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: true, applicable: true, capabilities: ['sceneRead'] }),
    plugin_job_start: () => ({ jobId: 'job-1', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    plugin_job_cancel: () => true,
  });
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  await store.refreshPlugins();

  let tree = await renderWithProviders(<PluginAnalysisCard store={store} />);
  const start = Array.from(document.body.querySelectorAll('button')).find((b) => b.textContent?.trim() === 'Analyze with plugin');
  assert.ok(start);
  await act(async () => { start.click(); });
  await settle(0);
  await tree.unmount(); // mode switch: the Prepare stack unmounts

  await act(async () => { fake.fire(JOB_PROGRESS_EVENT, { jobId: 'job-1', done: 3, total: 4 }); });
  tree = await renderWithProviders(<PluginAnalysisCard store={store} />);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-running"]'), 'still running after the switch');
  assert.ok(document.body.textContent?.includes('Step 3 of 4'));
  await tree.unmount();

  await act(async () => { fake.fire(JOB_RESULT_EVENT, jobResult('job-1')); });
  tree = await renderWithProviders(<PluginAnalysisCard store={store} />);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-result"]'), 'result kept while away');
  await tree.unmount();
});
