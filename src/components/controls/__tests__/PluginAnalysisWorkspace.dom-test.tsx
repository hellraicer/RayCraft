import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';

import { PluginAnalysisDetailPanel, PluginAnalysisMenuPanel } from '@/components/controls/PluginAnalysisWorkspace';
import { describeSideloadError } from '@/components/settings/SideloadedPluginDialogs';
import { i18n } from '@lingui/core';
import { PluginReadPermissionControl, type ReadPermissionApi } from '@/components/settings/PluginReadPermissionControl';
import { JOB_PROGRESS_EVENT, JOB_RESULT_EVENT, PluginAnalysisStore } from '@/features/plugins/pluginAnalysis';
import type { PluginReadPermission } from '@/features/plugins/sideloadedPlugins';
import { fakeHost, jobResult, readPlugin } from '@/features/plugins/__tests__/helpers/pluginAnalysisFakes';
import { renderWithProviders, settle } from '@/utils/__tests__/helpers/renderDom';

/** Both columns of the AI Analysis workspace, as the Analysis stack docks them. */
function Workspace({ store }: { store: PluginAnalysisStore }) {
  return (
    <>
      <PluginAnalysisMenuPanel store={store} />
      <PluginAnalysisDetailPanel store={store} />
    </>
  );
}

function statusWord(): string | undefined {
  return document.body.querySelector('[data-testid="plugin-analysis-status"] [data-role="status-word"]')?.textContent ?? undefined;
}

function buttonByText(text: string): HTMLButtonElement | undefined {
  return Array.from(document.body.querySelectorAll('button'))
    .find((candidate) => candidate.textContent?.trim() === text) as HTMLButtonElement | undefined;
}

async function click(button: HTMLElement | undefined) {
  assert.ok(button, 'button exists');
  await act(async () => { button.click(); });
  await settle(0);
}

async function storeWith(granted: boolean, plugins = [readPlugin('r.one')]) {
  const fake = fakeHost({
    sideloaded_plugin_list: () => plugins,
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted, applicable: true, capabilities: ['sceneRead'] }),
    plugin_job_start: () => ({ jobId: 'job-1', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    plugin_job_cancel: () => true,
  });
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  await store.refreshPlugins();
  return { store, ...fake };
}

test('the workspace is empty without a plugin that reads the scene', async () => {
  const { store } = await storeWith(true, []);
  const tree = await renderWithProviders(<Workspace store={store} />);
  assert.equal(tree.container.textContent, '');
  await tree.unmount();
});

test('without permission the button says why and starts nothing', async () => {
  const { store, calls } = await storeWith(false);
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  const notice = document.body.querySelector('[data-testid="plugin-analysis-notice"]');
  assert.ok(notice?.textContent?.includes('may not read the scene yet'), notice?.textContent ?? 'no notice');
  assert.ok(!calls.some((call) => call.command === 'plugin_job_start'));
  await tree.unmount();
});

test('several plugins get a choice', async () => {
  const { store } = await storeWith(true, [readPlugin('r.one'), readPlugin('r.two')]);
  const tree = await renderWithProviders(<Workspace store={store} />);
  const select = document.body.querySelector('select');
  assert.ok(select);
  assert.deepEqual(Array.from(select.querySelectorAll('option')).map((option) => option.value), ['r.one', 'r.two']);
  await tree.unmount();
});

test('a running job shows progress and cancels; the result follows', async () => {
  const { store, calls, fire } = await storeWith(true);
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-running"]'));
  assert.equal(buttonByText('Analyze with plugin'), undefined, 'no second start while running');
  await act(async () => { fire(JOB_PROGRESS_EVENT, { jobId: 'job-1', done: 2, total: 5 }); });
  assert.ok(document.body.textContent?.includes('Step 2 of 5'));
  await click(buttonByText('Cancel'));
  assert.ok(calls.some((call) => call.command === 'plugin_job_cancel'));
  assert.ok(buttonByText('Cancelling…'));
  await act(async () => { fire(JOB_RESULT_EVENT, jobResult('job-1', { outcome: 'cancelled', summary: undefined })); });
  assert.ok(document.body.textContent?.includes('The analysis was cancelled.'));
  assert.ok(buttonByText('Analyze with plugin'));
  await tree.unmount();
});

test('the plugin\'s words stay text: HTML is shown, not rendered, and nothing is a link', async () => {
  const { store, fire } = await storeWith(true);
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  const html = '<b>bold</b><a href="https://example.invalid">click</a><img src=x onerror="alert(1)">';
  const base = jobResult('job-1');
  await act(async () => {
    fire(JOB_RESULT_EVENT, jobResult('job-1', {
      stale: true,
      summary: {
        ...base.summary!,
        title: html,
        message: `see https://example.invalid ${html}`,
        warnings: [{ code: 'x', message: html, modelId: null }],
      },
    }));
  });
  const statement = document.body.querySelector('[data-testid="plugin-analysis-statement"]');
  assert.ok(statement);
  assert.equal(statement.querySelector('b, a, img'), null, 'no element from plugin text');
  assert.ok(statement.textContent?.includes('<b>bold</b>'));
  assert.ok(statement.textContent?.includes('Report from Reader r.one'));
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-result"] a, [data-testid="plugin-analysis-warnings"] b, [data-testid="plugin-analysis-warnings"] img'), null);
  assert.equal(statusWord(), 'Out of date', 'stale result');
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-reanalyze"]'), 'stale offers analyze again');
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-metric-models"]')?.textContent?.includes('2 of 3'), true);
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-metric-warnings"]')?.textContent?.includes('1'), true);
  const unknown = document.body.querySelector('[data-testid="plugin-analysis-issue-x"]');
  assert.ok(unknown?.textContent?.includes('Note from the plugin'), 'unknown code is labelled as the plugin\'s');
  assert.ok(unknown?.querySelector('[data-testid="plugin-analysis-plugin-text"]')?.textContent?.includes('<img'), 'shown as text');
  await tree.unmount();
});

test('an unknown failure code is a general failure with the plugin\'s message', async () => {
  const { store, fire } = await storeWith(true);
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  const base = jobResult('job-1');
  await act(async () => {
    fire(JOB_RESULT_EVENT, jobResult('job-1', {
      summary: { ...base.summary!, status: 'failed', code: 'gpu-melted', codeKnown: false, message: 'my own reason' },
    }));
  });
  assert.equal(statusWord(), 'Error');
  assert.ok(document.body.textContent?.includes('does not know (gpu-melted)'));
  assert.ok(document.body.textContent?.includes('my own reason'));
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-reanalyze"]'), null);
  await tree.unmount();
});

test('the menu lists only working entries and the plugin version; Access shows the switches and a way to Settings', async () => {
  const { store } = await storeWith(true);
  const tree = await renderWithProviders(<Workspace store={store} />);
  const entries = Array.from(document.body.querySelectorAll('[data-testid="plugin-analysis-menu"] nav button'))
    .map((button) => button.getAttribute('data-entry'));
  assert.deepEqual(entries, ['analyze', 'access']);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-version"]')?.textContent?.includes('Version 1.0.0'));
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-detail"]')?.getAttribute('data-entry'), 'analyze');
  await click(document.body.querySelector('[data-entry="access"]') as HTMLElement);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-access"]'));
  assert.ok(buttonByText('Open plugin settings'));
  assert.equal(buttonByText('Analyze with plugin'), undefined);
  await tree.unmount();
});

test('the chosen plugin and menu entry survive leaving the workspace', async () => {
  const { store } = await storeWith(true, [readPlugin('r.one'), readPlugin('r.two')]);
  let tree = await renderWithProviders(<Workspace store={store} />);
  const select = document.body.querySelector('select') as HTMLSelectElement;
  await act(async () => {
    select.value = 'r.two';
    select.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await click(document.body.querySelector('[data-entry="access"]') as HTMLElement);
  await tree.unmount();
  tree = await renderWithProviders(<Workspace store={store} />);
  assert.equal((document.body.querySelector('select') as HTMLSelectElement).value, 'r.two');
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-detail"]')?.getAttribute('data-entry'), 'access');
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-version"]')?.textContent?.includes('Reader r.two'));
  await tree.unmount();
});
function permissionApi(initial: PluginReadPermission) {
  const sets: boolean[] = [];
  let current = initial;
  const api: ReadPermissionApi = {
    get: async () => current,
    set: async (_id, granted) => {
      sets.push(granted);
      current = { ...current, granted };
      return current;
    },
  };
  return { api, sets };
}

test('the read switch starts off, says what it controls, and turns on', async () => {
  const { api, sets } = permissionApi({ pluginId: 'r.one', granted: false, applicable: true, capabilities: ['sceneRead'] });
  const tree = await renderWithProviders(<PluginReadPermissionControl pluginId="r.one" pluginName="Reader" api={api} />);
  await settle(0);
  const toggle = document.body.querySelector('[role="switch"]') as HTMLButtonElement;
  assert.ok(toggle);
  assert.equal(toggle.getAttribute('aria-checked'), 'false');
  assert.ok(document.body.textContent?.includes('not a sandbox'));
  assert.ok(document.body.textContent?.includes('normal program with your user rights'));
  await click(toggle);
  assert.deepEqual(sets, [true]);
  assert.equal(toggle.getAttribute('aria-checked'), 'true');
  await tree.unmount();
});

test('a plugin that cannot read keeps the switch disabled and says so; a revoked one names the reason', async () => {
  const blocked = permissionApi({ pluginId: 'r.one', granted: false, applicable: false, capabilities: ['sceneRead'] });
  let tree = await renderWithProviders(<PluginReadPermissionControl pluginId="r.one" pluginName="Reader" api={blocked.api} />);
  await settle(0);
  assert.equal((document.body.querySelector('[role="switch"]') as HTMLButtonElement).disabled, true);
  assert.ok(document.body.textContent?.includes('cannot read the scene with this RayCraft version'));
  await tree.unmount();

  const revoked = permissionApi({ pluginId: 'r.one', granted: false, applicable: true, capabilities: ['sceneRead'], revokedBecause: 'newCapability' });
  tree = await renderWithProviders(<PluginReadPermissionControl pluginId="r.one" pluginName="Reader" api={revoked.api} />);
  await settle(0);
  assert.ok(document.body.textContent?.includes('asks for more access'));
  await tree.unmount();
});

test('host reasons for unknown capabilities and a too-new hostApi read as sentences', () => {
  const capability = describeSideloadError("unknown capability 'printFarm' (needs a newer RayCraft)");
  assert.ok(capability);
  assert.ok(i18n._(capability).includes('"printFarm", which this RayCraft version does not know'), i18n._(capability));
  const hostApi = describeSideloadError('hostApi 2 (this RayCraft serves up to 1); the package needs a newer RayCraft');
  assert.ok(hostApi);
  assert.ok(i18n._(hostApi).includes('host interface 2') && i18n._(hostApi).includes('up to 1'), i18n._(hostApi));
});

/** A store whose clock and permissions the test sets; `meshes` gives the plugin the meshRead capability. */
async function storeFor(options: { meshes?: boolean; scene?: boolean; mesh?: boolean; clock?: number[] } = {}) {
  const capabilities = options.meshes ? ['sceneRead', 'meshRead'] : ['sceneRead'];
  const plugin = readPlugin('r.one');
  plugin.manifest.capabilities = capabilities as typeof plugin.manifest.capabilities;
  const fake = fakeHost({
    sideloaded_plugin_list: () => [plugin],
    plugin_read_permission_get: (args) => ({
      pluginId: 'r.one',
      granted: args?.capability === 'meshRead' ? Boolean(options.mesh) : options.scene ?? true,
      applicable: true,
      capabilities,
    }),
    plugin_job_start: () => ({ jobId: 'job-1', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    plugin_job_cancel: () => true,
  });
  const times = [...(options.clock ?? [])];
  const store = new PluginAnalysisStore(fake.host, () => times.shift() ?? 0);
  await store.attach();
  await store.refreshPlugins();
  return { store, ...fake };
}

function warning(code: string, message = `plugin says ${code}`) {
  return { code, message, modelId: null };
}

async function finishWith(fire: (event: string, payload: unknown) => void, extra: Parameters<typeof jobResult>[1]) {
  await act(async () => { fire(JOB_RESULT_EVENT, jobResult('job-1', extra)); });
}

test('before the first run: Ready, one sentence, the main button; privacy folds open on request', async () => {
  const { store } = await storeFor();
  const tree = await renderWithProviders(<Workspace store={store} />);
  assert.equal(statusWord(), 'Ready');
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-status"]')?.textContent?.includes('Nothing in the scene is changed'));
  assert.ok(buttonByText('Analyze with plugin'));
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-result"]'), null);
  const privacy = document.body.querySelector('[data-testid="plugin-analysis-privacy"] button') as HTMLButtonElement;
  assert.equal(privacy.getAttribute('aria-expanded'), 'false');
  assert.ok(!document.body.textContent?.includes('No file paths'));
  await click(privacy);
  assert.equal(privacy.getAttribute('aria-expanded'), 'true');
  assert.ok(document.body.textContent?.includes('No file paths'));
  await tree.unmount();
});

test('running: progress bar with step and percent, announced as status', async () => {
  const { store, fire } = await storeFor();
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  await act(async () => { fire(JOB_PROGRESS_EVENT, { jobId: 'job-1', done: 1, total: 4 }); });
  assert.equal(statusWord(), 'Running');
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-status"]')?.getAttribute('role'), 'status');
  assert.equal(document.body.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow'), '25');
  assert.ok(document.body.textContent?.includes('Step 1 of 4 · 25 %'));
  await tree.unmount();
});

test('done without warnings: Done, models and duration measured by RayCraft, no warning list', async () => {
  const { store, fire } = await storeFor({ clock: [1_000, 3_500] });
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  const base = jobResult('job-1');
  await finishWith(fire, { summary: { ...base.summary!, status: 'ok', modelsProcessed: 3, warnings: [] } });
  assert.equal(statusWord(), 'Done');
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-metric-models"]')?.textContent?.includes('3 of 3'));
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-metric-duration"]')?.textContent?.includes('2.5 s'));
  const metrics = document.body.querySelector('[data-testid="plugin-analysis-metrics"]')!;
  assert.equal(metrics.children.length, 3, 'models, warnings and duration share one wrapping row');
  assert.ok(metrics.className.includes('flex-wrap'));
  const modelsTile = document.body.querySelector('[data-testid="plugin-analysis-metric-models"]')!;
  assert.equal(modelsTile.firstElementChild?.textContent, 'Models', 'the visible label is short, so it is never cut off');
  assert.equal(modelsTile.getAttribute('title'), 'Models checked');
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-detail"]')!.className.includes('custom-scrollbar'), 'the body scrolls inside the card');
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-warnings"]'), null);
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-badge-analyze"]')?.textContent, 'Done');
  await tree.unmount();
});

test('geometry-unavailable: RayCraft words; a package without meshRead says so instead of offering a switch', async () => {
  const { store, fire } = await storeFor({ meshes: false });
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  await finishWith(fire, {});
  const card = document.body.querySelector('[data-testid="plugin-analysis-issue-geometry-unavailable"]');
  assert.ok(card?.textContent?.includes('Model shapes not shared'));
  assert.ok(card?.textContent?.includes('cannot read model shapes'));
  assert.equal(buttonByText('Allow access to models'), undefined);
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-badge-analyze"]')?.textContent, '1');
  await tree.unmount();
});

test('geometry-unavailable with a meshRead package: the action opens Access, it does not switch anything', async () => {
  const { store, fire, calls } = await storeFor({ meshes: true, mesh: false });
  const tree = await renderWithProviders(<Workspace store={store} />);
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-badge-access"]')?.textContent, 'Scene only');
  await click(buttonByText('Analyze with plugin'));
  await finishWith(fire, {});
  await click(buttonByText('Allow access to models'));
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-detail"]')?.getAttribute('data-entry'), 'access');
  assert.ok(!calls.some((call) => call.command === 'plugin_read_permission_set'), 'no permission changed by the jump');
  await tree.unmount();
});

test('many warnings: the first four, the rest behind a button', async () => {
  const { store, fire } = await storeFor();
  const tree = await renderWithProviders(<Workspace store={store} />);
  await click(buttonByText('Analyze with plugin'));
  const base = jobResult('job-1');
  const codes = ['unknown-model', 'geometry-reduced', 'unbaked-modifiers', 'unknown-plate', 'mesh-too-large', 'odd-one', 'odd-two'];
  await finishWith(fire, { summary: { ...base.summary!, warnings: codes.map((code) => warning(code)) } });
  const visible = () => document.body.querySelectorAll('[data-testid="plugin-analysis-warnings"] > li').length;
  assert.equal(visible(), 4);
  await click(buttonByText('Show 3 more'));
  assert.equal(visible(), 7);
  assert.ok(buttonByText('Show fewer'));
  await tree.unmount();
});

test('the access badge follows the switches', async () => {
  const { store } = await storeFor({ scene: false });
  const tree = await renderWithProviders(<Workspace store={store} />);
  assert.equal(document.body.querySelector('[data-testid="plugin-analysis-badge-access"]')?.textContent, 'Off');
  await click(document.body.querySelector('[data-entry="access"]') as HTMLElement);
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-access-status"]')?.textContent?.includes('Off'));
  assert.ok(document.body.querySelector('[data-testid="plugin-analysis-no-meshes"]'));
  await tree.unmount();
});