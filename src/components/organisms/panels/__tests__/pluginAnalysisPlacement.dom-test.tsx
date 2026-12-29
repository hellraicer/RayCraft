import assert from 'node:assert/strict';
import test from 'node:test';
import React, { act } from 'react';

import { TopBar } from '@/components/layout/TopBar';
import { PluginAnalysisDetailPanel, PluginAnalysisMenuPanel } from '@/components/controls/PluginAnalysisWorkspace';
import { PreparePanelStack, type PreparePanelStackProps } from '@/components/organisms/panels/PreparePanelStack';
import { AnalysisPanelStack } from '@/components/organisms/panels/AnalysisPanelStack';
import { DEFAULT_VIEW3D_SETTINGS } from '@/components/settings/view3dPreferences';
import { JOB_PROGRESS_EVENT, JOB_RESULT_EVENT, PluginAnalysisStore } from '@/features/plugins/pluginAnalysis';
import { isPluginAnalysisAvailable, shouldLeaveAnalysisMode } from '@/features/plugins/usePluginSceneRead';
import { fakeHost, jobResult, readPlugin } from '@/features/plugins/__tests__/helpers/pluginAnalysisFakes';
import type { SupportMode } from '@/supports/types';
import { renderWithProviders, settle } from '@/utils/__tests__/helpers/renderDom';

/*
 * The plugin analysis lives in its own workflow step, "AI Analysis", right of
 * Printing. It is the hidden `analysis` mode, shown only while a plugin that
 * reads the scene is installed. Prepare no longer holds a copy.
 */

const noop = () => {};
// i18n-ignore: English test labels of the workflow steps
const STEP_LABELS = ['Prepare', 'Support', 'Export', 'Printing', 'AI Analysis'];

/** Renders the top bar, clicks every workflow step, and reports labels, disabled steps and modes reached. */
async function workflowSteps(options: { analysisAvailable?: boolean; hasModels?: boolean; mode?: SupportMode }) {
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
    mode: options.mode ?? 'export',
    onModeChange: (next: SupportMode) => { reached.push(next); },
    hasModels: options.hasModels ?? true,
    hasPrintingData: true,
    analysisAvailable: options.analysisAvailable,
    viewType: 'standard',
    overhangViewActive: false,
    heatmapColors: ['#0000ff', '#ff0000'],
  } as Record<string, unknown>, {
    // Every other callback is a no-op; optional flags stay undefined.
    get: (target, key) => (key in target ? target[key as string] : (typeof key === 'string' && key.startsWith('on') ? noop : undefined)),
  }) as unknown as React.ComponentProps<typeof TopBar>;
  const tree = await renderWithProviders(<TopBar {...props} />);
  const buttons = Array.from(tree.container.querySelectorAll('button'))
    .filter((button) => STEP_LABELS.includes(button.getAttribute('aria-label') ?? ''));
  const labels = buttons.map((button) => button.getAttribute('aria-label'));
  const disabled = buttons.filter((button) => button.disabled).map((button) => button.getAttribute('aria-label'));
  const active = buttons.find((button) => button.getAttribute('aria-current') === 'step')?.getAttribute('aria-label') ?? null;
  for (const button of buttons) {
    await act(async () => { button.click(); });
  }
  await tree.unmount();
  return { labels, disabled, active, reached: [...new Set(reached)] };
}

const WORKSPACE_PANELS = new Set<unknown>([PluginAnalysisMenuPanel, PluginAnalysisDetailPanel]);

/** The element types a panel stack renders, flattened. */
function typesIn(node: React.ReactNode, found: unknown[] = []): unknown[] {
  if (Array.isArray(node)) {
    for (const child of node) typesIn(child, found);
    return found;
  }
  if (!React.isValidElement(node)) return found;
  found.push(node.type);
  typesIn((node.props as { children?: React.ReactNode }).children, found);
  return found;
}

function prepareStack(): React.ReactNode {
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
  } as unknown as PreparePanelStackProps;
  return PreparePanelStack(props);
}

test('without an analysis plugin the top bar has the four steps and no way into the analysis mode', async () => {
  const steps = await workflowSteps({});
  assert.deepEqual(steps.labels, STEP_LABELS.slice(0, 4));
  assert.ok(!steps.reached.includes('analysis'), `reached: ${steps.reached.join(', ')}`);
});

test('with an analysis plugin "AI Analysis" is the fifth step, right of Printing, and opens the analysis mode', async () => {
  const steps = await workflowSteps({ analysisAvailable: true });
  assert.deepEqual(steps.labels, STEP_LABELS);
  assert.deepEqual(steps.reached, ['prepare', 'support', 'export', 'printing', 'analysis']);
});

test('without models AI Analysis is locked like Support and Export', async () => {
  const steps = await workflowSteps({ analysisAvailable: true, hasModels: false, mode: 'prepare' });
  // i18n-ignore
  assert.deepEqual(steps.disabled, ['Support', 'Export', 'Printing', 'AI Analysis']);
  assert.deepEqual(steps.reached, ['prepare']);
});

test('the open AI Analysis step is shown as active', async () => {
  const steps = await workflowSteps({ analysisAvailable: true, mode: 'analysis' });
  assert.equal(steps.active, 'AI Analysis');
});

test('Prepare holds no plugin analysis; the Analysis stack holds the workspace and none of the old island cards', () => {
  const prepareTypes = typesIn(prepareStack());
  assert.equal(prepareTypes.some((type) => WORKSPACE_PANELS.has(type)), false);
  const analysisTypes = typesIn(AnalysisPanelStack());
  assert.deepEqual(analysisTypes, [React.Fragment, PluginAnalysisMenuPanel, PluginAnalysisDetailPanel]);
});

test('removing the plugin while AI Analysis is open sends the user back to Prepare', async () => {
  let installed = [readPlugin('r.one')];
  const fake = fakeHost({ sideloaded_plugin_list: () => installed, plugin_job_active: () => null });
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  assert.equal(shouldLeaveAnalysisMode('analysis', store.getState().pluginsLoaded, isPluginAnalysisAvailable(store.getState())), false, 'not before the first list');
  await store.refreshPlugins();
  assert.equal(isPluginAnalysisAvailable(store.getState()), true);
  assert.equal(shouldLeaveAnalysisMode('analysis', true, true), false);

  const tree = await renderWithProviders(<><PluginAnalysisMenuPanel store={store} /><PluginAnalysisDetailPanel store={store} /></>);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-menu"]'));
  installed = [];
  await act(async () => { await store.refreshPlugins(); });
  const state = store.getState();
  assert.equal(isPluginAnalysisAvailable(state), false);
  assert.equal(shouldLeaveAnalysisMode('analysis', state.pluginsLoaded, isPluginAnalysisAvailable(state)), true);
  assert.equal(shouldLeaveAnalysisMode('prepare', state.pluginsLoaded, false), false, 'other modes stay');
  assert.equal(tree.container.textContent, '', 'the panels disappear with the plugin');
  await tree.unmount();
});

test('a running job and its result survive leaving AI Analysis and coming back', async () => {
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
  const workspace = () => <><PluginAnalysisMenuPanel store={store} /><PluginAnalysisDetailPanel store={store} /></>;

  let tree = await renderWithProviders(workspace());
  const start = Array.from(document.body.querySelectorAll('button')).find((b) => b.textContent?.trim() === 'Analyze with plugin');
  assert.ok(start);
  await act(async () => { start.click(); });
  await settle(0);
  await tree.unmount(); // mode switch: the Analysis stack unmounts

  await act(async () => { fake.fire(JOB_PROGRESS_EVENT, { jobId: 'job-1', done: 3, total: 4 }); });
  tree = await renderWithProviders(workspace());
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-running"]'), 'still running after the switch');
  assert.ok(document.body.textContent?.includes('Step 3 of 4'));
  await tree.unmount();

  await act(async () => { fake.fire(JOB_RESULT_EVENT, jobResult('job-1', { stale: true })); });
  tree = await renderWithProviders(workspace());
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-result"]'), 'result kept while away');
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-status"] [data-role="status-word"]')?.textContent, 'Out of date', 'stale status kept');
  await tree.unmount();
});
