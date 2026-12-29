import assert from 'node:assert/strict';
import test from 'node:test';
import { act } from 'react';
import { i18n } from '@lingui/core';

import { PluginAnalysisDetailPanel, PluginAnalysisMenuPanel } from '@/components/controls/PluginAnalysisWorkspace';
import { JOB_BLOCK_EVENT, actionEntryId } from '@/features/plugins/pluginActions';
import { JOB_RESULT_EVENT, PluginAnalysisStore } from '@/features/plugins/pluginAnalysis';
import { actionsMenu } from '@/features/plugins/__tests__/helpers/actionsMenuFakes';
import { fakeHost, jobResult, readPlugin } from '@/features/plugins/__tests__/helpers/pluginAnalysisFakes';
import { renderWithProviders, settle } from '@/utils/__tests__/helpers/renderDom';
import { addPrinterProfileFromPreset, removePrinterProfile, setActivePrinterProfile } from '@/features/profiles/profileStore';
import { installExternalProfilePlugin, uninstallExternalProfilePlugin } from '@/features/plugins/pluginRegistry';

function Workspace({ store }: { store: PluginAnalysisStore }) {
  return (
    <>
      <PluginAnalysisMenuPanel store={store} />
      <PluginAnalysisDetailPanel store={store} />
    </>
  );
}

const $ = (selector: string) => document.body.querySelector(selector);
const $$ = (selector: string) => Array.from(document.body.querySelectorAll(selector));

async function click(element: Element | null | undefined) {
  assert.ok(element, 'element exists');
  await act(async () => { (element as HTMLElement).click(); });
  await settle(0);
}

async function typeInto(element: Element | null, value: string) {
  assert.ok(element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement, 'input exists');
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(element), 'value')!.set!;
  await act(async () => {
    setter.call(element, value);
    element.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

async function choose(element: Element | null, value: string) {
  assert.ok(element instanceof HTMLSelectElement, 'select exists');
  await act(async () => {
    element.value = value;
    element.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

async function setup(extra: Record<string, (args?: Record<string, unknown>) => unknown> = {}, granted = true) {
  document.body.innerHTML = ''; // a failed test must not leave its tree to the next
  const fake = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted, applicable: true, capabilities: ['sceneRead'] }),
    plugin_actions_menu: () => actionsMenu(),
    plugin_action_start: () => ({ jobId: 'job-a', hostSessionId: 'hs' }),
    plugin_choices_start: () => ({ jobId: 'c-1', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    plugin_job_cancel: () => true,
    ...extra,
  });
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  await store.refreshPlugins();
  window.localStorage.clear();
  const tree = await renderWithProviders(<Workspace store={store} />);
  return { store, tree, ...fake };
}

test('the menu shows the manifest groups in order, the chosen action and the reason a locked one cannot start', async () => {
  const { store, tree } = await setup();
  assert.deepEqual($$('[data-group]').map((group) => group.getAttribute('data-group')), ['check', 'data']);
  assert.deepEqual($$('[data-group="check"] [data-entry]').map((entry) => entry.getAttribute('data-entry')),
    ['action:geometry.check', 'action:layers.check', 'action:future.thing']);
  assert.ok(!$('[data-entry="analyze"]'), 'no v1 entry next to a manifest menu');
  assert.ok($('[data-entry="access"]'));
  assert.equal($('[aria-current="page"]')?.getAttribute('data-entry'), 'action:geometry.check');
  const locked = $('[data-entry="action:future.thing"]');
  assert.equal(locked?.getAttribute('data-locked'), 'true');
  assert.ok(locked?.querySelector('[data-role="lock-reason"]')?.textContent?.includes('newer RayCraft'));
  await act(async () => store.selectEntry(actionEntryId('future.thing')));
  assert.equal($('[data-testid="plugin-analysis-lock"]')?.getAttribute('data-reason'), 'locked');
  assert.equal(($('[data-testid="plugin-analysis-start"]') as HTMLButtonElement).disabled, true);
  await tree.unmount();
});

test('without read permission scene actions are locked with a way to Access; sceneless ones stay startable', async () => {
  const { store, tree } = await setup({}, false);
  assert.ok($('[data-entry="action:geometry.check"] [data-role="lock-reason"]')?.textContent?.includes('read the scene'));
  assert.ok(!$('[data-entry="action:models.rollback"]')?.getAttribute('data-locked'));
  const access = Array.from(document.querySelectorAll('[data-testid="plugin-analysis-lock"] button')).find((button) => button.textContent?.includes('Open Access'));
  await click(access);
  assert.equal(store.getState().activeEntryId, 'access');
  await tree.unmount();
});

test('an action without options starts with its scope', async () => {
  const { tree, calls } = await setup();
  assert.ok($('[data-testid="plugin-analysis-scope"]'), 'two scopes: a choice');
  await click($('[data-testid="plugin-analysis-start"]'));
  const start = calls.find((call) => call.command === 'plugin_action_start');
  assert.deepEqual((start?.args as { start: { scope: unknown; options: unknown } }).start.scope, { kind: 'all' });
  assert.ok($('[data-testid="plugin-analysis-running"]'));
  await tree.unmount();
});

test('the options form: visibleIf, checks in RayCraft words, units, help; only shown options are sent and remembered', async () => {
  const { store, tree, calls } = await setup();
  await act(async () => store.selectEntry(actionEntryId('layers.check')));
  assert.ok(!$('[data-testid="plugin-analysis-option-peel-limit-n"]'));
  await click($('[data-testid="plugin-analysis-option-peel-limit"] button'));
  const limit = $('[data-testid="plugin-analysis-option-peel-limit-n"]');
  assert.ok(limit, 'shown once the toggle is on');
  assert.equal(limit.querySelector('[data-role="option-help"]')?.textContent, 'Force per layer');
  assert.ok(limit.textContent?.includes('N'), 'unit symbol');
  await typeInto(limit.querySelector('input'), '900');
  assert.equal(limit.querySelector('[data-role="option-problem"]')?.textContent, 'Enter a value from 1 to 500.');
  await click($('[data-testid="plugin-analysis-start"]'));
  assert.ok(!calls.some((call) => call.command === 'plugin_action_start'), 'no start with a problem');
  assert.ok($('[data-testid="plugin-analysis-form-blocked"]'));
  await typeInto(limit.querySelector('input'), '40');
  await typeInto($('[data-testid="plugin-analysis-option-passes"] input'), '2.5');
  assert.equal($('[data-testid="plugin-analysis-option-passes"] [data-role="option-problem"]')?.textContent, 'Enter a whole number.');
  await typeInto($('[data-testid="plugin-analysis-option-passes"] input'), '3');
  await choose($('[data-testid="plugin-analysis-option-detail"] select'), 'fast');
  await click($('[data-testid="plugin-analysis-start"]'));
  const start = calls.find((call) => call.command === 'plugin_action_start');
  const options = (start?.args as { start: { options: Record<string, unknown> } }).start.options;
  assert.equal(options.detail, 'fast');
  assert.equal(options['peel-limit-n'], 40);
  assert.equal(options.passes, 3);
  assert.ok(String(window.localStorage.getItem('ai-analysis-options-v1')).includes('"fast"'));
  await tree.unmount();
});

test('confirm: the plugin\'s question first, then the start; the plugin.list shows loading, entries and an empty list', async () => {
  const { store, tree, calls, fire } = await setup();
  await act(async () => store.selectEntry(actionEntryId('models.rollback')));
  await settle(0);
  assert.equal($('[data-role="list-state"]')?.getAttribute('data-state'), 'loading');
  assert.equal(($('[data-testid="plugin-analysis-start"]') as HTMLButtonElement).disabled, true, 'no start while the list loads');
  await act(async () => {
    fire(JOB_BLOCK_EVENT, { jobId: 'c-1', index: 0, block: { type: 'choices', id: 'c', items: [] } });
    fire(JOB_RESULT_EVENT, jobResult('c-1', { sceneRevision: null }));
  });
  assert.equal($('[data-role="list-state"]')?.getAttribute('data-state'), 'empty');
  await click($('[data-testid="plugin-analysis-start"]'));
  assert.equal($('[data-testid="plugin-analysis-confirm-text"]')?.textContent, 'This deletes the newest model.');
  assert.ok(!calls.some((call) => call.command === 'plugin_action_start'));
  await click($('[data-testid="plugin-analysis-confirm-yes"]'));
  assert.ok(calls.some((call) => call.command === 'plugin_action_start'), 'started after the confirmation');
  await tree.unmount();
});

test('a failed list says so', async () => {
  const { store, tree } = await setup({ plugin_choices_start: () => { throw new Error("a job of 'r.one' is already running"); } });
  await act(async () => store.selectEntry(actionEntryId('models.rollback')));
  await settle(0);
  const state = $('[data-role="list-state"]');
  assert.equal(state?.getAttribute('data-state'), 'error');
  assert.ok(state?.textContent?.includes('Another job is running'));
  await tree.unmount();
});

test('all five blocks render as plain text in the tile and card design', async () => {
  const { tree, fire } = await setup();
  await click($('[data-testid="plugin-analysis-start"]'));
  const html = '<img src=x onerror=alert(1)><a href="https://x">link</a>';
  await act(async () => {
    const block = (index: number, value: object) => fire(JOB_BLOCK_EVENT, { jobId: 'job-a', index, block: value });
    block(0, { type: 'metrics', id: 'm1', title: { en: 'Figures', de: 'Zahlen' }, items: [
      { key: 'max-islands', label: { en: 'Max. islands', de: 'Max. Inseln' }, value: 4, unit: 'count', decimals: 0, rating: 'warn' },
      { key: 'volume', label: { en: 'Volume', de: 'Volumen' }, value: 12.345, unit: 'ml', decimals: 1, rating: 'ok' },
      { key: 'watertight', label: { en: 'Watertight', de: 'Dicht' }, value: false, rating: 'bad' },
    ] });
    block(1, { type: 'findings', id: 'f1', items: [
      { severity: 'info', code: 'note', text: { en: 'Just a note', de: 'Nur ein Hinweis' }, modelId: null },
      { severity: 'error', code: 'open-edge', text: { en: html, de: html }, modelId: 'm-1' },
    ] });
    block(2, { type: 'table', id: 't1', columns: [
      { key: 'name', label: { en: 'Model', de: 'Modell' }, kind: 'text' },
      { key: 'area', label: { en: 'Area', de: 'Fläche' }, kind: 'number', unit: 'mm2', decimals: 1 },
      { key: 'ok', label: { en: 'OK', de: 'OK' }, kind: 'bool' },
    ], rows: [{ name: 'Box', area: 120.55, ok: true }, { name: 'Vase', area: null, ok: false }] });
    block(3, { type: 'series', id: 's1', x: { kind: 'layer', label: { en: 'Layer', de: 'Schicht' }, unit: 'layers' }, layerHeightMm: 0.05,
      lines: [{ key: 'area', label: { en: 'Area', de: 'Fläche' }, unit: 'mm2', values: [120.5, 121, null, 98.2] }],
      thresholds: [{ lineKey: 'area', value: 110, rating: 'warn' }] });
    block(4, { type: 'text', id: 'x1', paragraphs: [{ en: 'First paragraph', de: 'Erster Absatz' }, { en: html, de: html }] });
    fire(JOB_RESULT_EVENT, jobResult('job-a', { blocks: { shown: 5, hidden: 1, invalid: 2 }, summary: { ...jobResult('job-a').summary!, status: 'ok', warnings: [] } }));
  });
  const blocks = $('[data-testid="plugin-analysis-blocks"]');
  assert.ok(blocks);
  assert.deepEqual($$('[data-block-type]').map((entry) => entry.getAttribute('data-block-type')), ['metrics', 'findings', 'table', 'series', 'text']);
  assert.equal($('[data-testid="plugin-analysis-block-metric-max-islands"]')?.textContent, 'Max. islands4');
  assert.ok($('[data-testid="plugin-analysis-block-metric-volume"]')?.textContent?.includes('12.3 ml'));
  assert.ok($('[data-testid="plugin-analysis-block-metric-watertight"]')?.textContent?.includes('No'));
  const findings = $$('[data-testid^="plugin-analysis-finding-"]').map((entry) => entry.getAttribute('data-testid'));
  assert.deepEqual(findings, ['plugin-analysis-finding-open-edge', 'plugin-analysis-finding-note'], 'errors first');
  const headers = $$('[data-testid="plugin-analysis-block-table"] th').map((th) => th.textContent);
  assert.deepEqual(headers, ['Model', 'Area (mm²)', 'OK']);
  assert.ok($('[data-testid="plugin-analysis-block-table"] tbody')?.textContent?.includes('–'));
  assert.ok($('[data-testid="plugin-analysis-block-series"] svg path'));
  assert.ok(blocks.textContent?.includes('First paragraph'));
  assert.ok(blocks.textContent?.includes(html), 'markup shown as text');
  assert.equal(blocks.querySelector('img'), null);
  assert.equal(blocks.querySelector('a'), null);
  assert.ok($('[data-testid="plugin-analysis-blocks-invalid"]')?.textContent?.includes('not shown: 2'));
  assert.ok($('[data-testid="plugin-analysis-blocks-hidden"]'));
  await tree.unmount();
});

test('host refusals and host limits read as sentences', async () => {
  const { tree, fire, calls } = await setup({ plugin_action_start: () => { throw new Error("invalid-options: option 'detail' is not one of the choices"); } });
  await click($('[data-testid="plugin-analysis-start"]'));
  const notice = $('[data-testid="plugin-analysis-notice"]');
  assert.equal(notice?.getAttribute('data-code'), 'invalid-options');
  assert.ok(notice?.textContent?.includes('The options do not fit'));
  await tree.unmount();

  const second = await setup();
  await click($('[data-testid="plugin-analysis-start"]'));
  await act(async () => {
    second.fire(JOB_RESULT_EVENT, jobResult('job-a', { outcome: 'failed', summary: undefined, failure: { kind: 'protocol', message: 'blocks above 8 MiB', code: 'result-too-large' } }));
  });
  assert.ok($('[data-testid="plugin-analysis-status"]')?.textContent?.includes('more result data than RayCraft accepts'));
  await second.tree.unmount();
  void fire; void calls;
});

test('plugin texts follow the UI language', async () => {
  await act(async () => i18n.activate('de'));
  try {
    const { tree } = await setup();
    assert.ok($('[data-entry="action:layers.check"]')?.textContent?.includes('Schichtprüfung'));
    assert.ok($('[data-group="check"]')?.textContent?.includes('Prüfungen'));
    await tree.unmount();
  } finally {
    await act(async () => i18n.activate('en'));
  }
});

test('a v1 plugin without menu keeps Analysis and Access', async () => {
  const { tree } = await setup({ plugin_actions_menu: () => ({ state: 'none', problems: [], hostFeatures: ['actions2'] }) });
  assert.deepEqual($$('nav [data-entry]').map((entry) => entry.getAttribute('data-entry')), ['analyze', 'access']);
  await tree.unmount();
});

test('menu texts wrap to two lines and keep the full text as tooltip, also next to a status badge', async () => {
  const long = 'A very long action title that does not fit into one line of the narrow menu column at all';
  const menu = actionsMenu();
  menu.menu!.actions[1] = { ...menu.menu!.actions[1], title: { en: long, de: long } };
  const { tree, fire } = await setup({ plugin_actions_menu: () => menu });
  await click($('[data-testid="plugin-analysis-start"]'));
  await act(async () => { fire(JOB_RESULT_EVENT, jobResult('job-a')); });
  const entry = $('[data-entry="action:geometry.check"]');
  assert.ok(entry?.querySelector('[data-testid="plugin-analysis-badge-action:geometry.check"]'), 'badge shown');
  const title = entry?.querySelector('[data-role="entry-title"]');
  assert.ok(title?.className.includes('line-clamp-2') && !title.className.includes('truncate'));
  assert.ok(entry?.querySelector('[data-role="entry-subtitle"]')?.className.includes('line-clamp-2'));
  assert.ok(entry?.getAttribute('title')?.startsWith(long));
  assert.ok($('[data-testid="plugin-analysis-menu"]')?.className.includes('custom-scrollbar'), 'RayCraft scrollbar in the card');
  await tree.unmount();
});

test("curve: different units get their own labelled scale, a limit sits on its line's scale", async () => {
  const { tree, fire } = await setup();
  await click($('[data-testid="plugin-analysis-start"]'));
  await act(async () => {
    fire(JOB_BLOCK_EVENT, { jobId: 'job-a', index: 0, block: { type: 'series', id: 's1', x: { kind: 'layer', label: { en: 'Layer', de: 'Schicht' } },
      lines: [
        { key: 'area', label: { en: 'Area', de: 'Fläche' }, unit: 'mm2', values: [100, 1400, 700] },
        { key: 'peel', label: { en: 'Peel', de: 'Abzug' }, unit: 'n', values: [2, 8, 5] },
      ],
      thresholds: [{ lineKey: 'peel', value: 6, rating: 'warn' }] } });
    fire(JOB_RESULT_EVENT, jobResult('job-a'));
  });
  const series = $('[data-testid="plugin-analysis-block-series"]');
  assert.equal(series?.getAttribute('data-scales'), '2');
  assert.deepEqual($$('[data-role="axis-max"] [data-scale]').map((label) => label.textContent), ['1,400.00 mm²', '8.00 N']);
  assert.deepEqual($$('[data-role="axis-min"] [data-scale]').map((label) => label.textContent), ['100.00 mm²', '2.00 N']);
  const limit = series?.querySelector('line[data-line-key="peel"]');
  assert.equal(limit?.getAttribute('data-scale'), '1');
  // 6 N on the 2..8 N scale: 6 + (1 - 4/6) * 108 = 42.
  assert.equal(Number(limit?.getAttribute('y1')).toFixed(1), '42.0');
  assert.ok(series?.querySelector('li[data-line-key="peel"]')?.textContent?.includes('right scale'));
  assert.ok(series?.querySelector('[data-role="threshold"]')?.textContent?.includes('Limit Peel: 6.00 N'));
  await tree.unmount();
});

/** The menu with `layers.check` accepting print settings and a one-decimal number option. */
function attachMenu() {
  const view = actionsMenu();
  const layersCheck = view.menu!.actions.find((action) => action.id === 'layers.check')!;
  layersCheck.accepts = ['printSettings'];
  layersCheck.options = [
    ...layersCheck.options,
    { id: 'gap', type: 'number', unit: 'mm', min: 0, max: 5, step: 0.1, decimals: 1, default: 1.5, label: { en: 'Gap', de: 'Abstand' } },
  ];
  return view;
}

test('print settings attachment: off by default, refused without a printer, the sent values visible when ticked', async () => {
  const { store, tree, calls } = await setup({ plugin_actions_menu: () => attachMenu() });
  await act(async () => store.selectEntry(actionEntryId('layers.check')));
  const toggle = $('[data-testid="plugin-analysis-attach-print-settings"]');
  assert.ok(toggle, 'shown for an action that accepts printSettings');
  assert.ok(toggle.hasAttribute('disabled') || toggle.getAttribute('aria-disabled') === 'true', 'no printer: nothing to attach');
  assert.ok($('[data-testid="plugin-analysis-attachment"]')?.textContent?.includes('No printer profile'));
  await act(async () => store.selectEntry(actionEntryId('geometry.check')));
  assert.ok(!$('[data-testid="plugin-analysis-attach-print-settings"]'), 'not offered when the action does not accept it');
  await tree.unmount();

  installExternalProfilePlugin({
    schemaVersion: 1, id: 'test.ai-attach', name: 'Attach', version: '1.0.0',
    printerPresets: [{ presetId: 'test.ai-attach-printer', profileVersion: 1, manufacturer: 'Test', name: 'Attach Printer',
      buildVolumeMm: { width: 100, depth: 60, height: 120 }, display: { resolutionX: 2048, resolutionY: 1152, outputFormat: '.png' } }],
  });
  const printerId = addPrinterProfileFromPreset('test.ai-attach-printer');
  setActivePrinterProfile(printerId);
  try {
    const second = await setup({ plugin_actions_menu: () => attachMenu() });
    await act(async () => second.store.selectEntry(actionEntryId('layers.check')));
    assert.ok(!$('[data-testid="plugin-analysis-attachment-content"]'), 'nothing shown or sent before the click');
    await click($('[data-testid="plugin-analysis-attach-print-settings"]'));
    const content = $('[data-testid="plugin-analysis-attachment-content"]');
    assert.ok(content?.textContent?.includes('Attach Printer'));
    assert.match(content?.querySelector('[data-role="attachment-size"]')?.textContent ?? '', /KiB of at most 64 KiB/);
    const keys = Array.from(content!.querySelectorAll('[data-role="attachment-values"] dt')).map((dt) => dt.textContent ?? '');
    assert.ok(keys.some((key) => key.startsWith('printer.')), 'printer values listed under their contract names');
    assert.ok(!keys.some((key) => /path|host|ip|password|token/i.test(key)), 'no paths, addresses or credentials');
    await click($('[data-testid="plugin-analysis-start"]'));
    const start = second.calls.find((call) => call.command === 'plugin_action_start');
    const attachments = (start?.args as { start: { attachments: { kind: string; printer: { display?: { resolutionX?: number } } }[] } }).start.attachments;
    assert.equal(attachments.length, 1);
    assert.equal(attachments[0].kind, 'printSettings');
    assert.equal(attachments[0].printer.display?.resolutionX, 2048, 'the active printer as sceneRead describes it');
    await second.tree.unmount();
  } finally {
    removePrinterProfile(printerId);
    uninstallExternalProfilePlugin('test.ai-attach');
  }
  assert.ok(!calls.some((call) => call.command === 'plugin_action_start'), 'the first tree never started');
});

test('the chosen scope survives a rebuilt form; numbers read in the UI language', async () => {
  await act(async () => i18n.activate('de'));
  try {
    const first = await setup({ plugin_actions_menu: () => attachMenu() });
    await act(async () => first.store.selectEntry(actionEntryId('layers.check')));
    assert.equal(($('[data-testid="plugin-analysis-option-gap"] input') as HTMLInputElement | null)?.value, '1,5');
    await choose($('[data-testid="plugin-analysis-scope"] select'), 'models');
    await first.tree.unmount();
    const second = await setup({ plugin_actions_menu: () => attachMenu() });
    await act(async () => second.store.selectEntry(actionEntryId('layers.check')));
    assert.equal(($('[data-testid="plugin-analysis-scope"] select') as HTMLSelectElement | null)?.value, 'models');
    await click($('[data-testid="plugin-analysis-reset"]'));
    assert.equal(($('[data-testid="plugin-analysis-scope"] select') as HTMLSelectElement | null)?.value, 'all');
    await second.tree.unmount();
  } finally {
    await act(async () => i18n.activate('en'));
  }
});
