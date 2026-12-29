import assert from 'node:assert/strict';
import test from 'node:test';

import {
  acceptsPrintSettings,
  forgetOptions,
  forgetScope,
  MAX_ATTACHMENT_BYTES,
  printSettingsAttachment,
  rememberedScope,
  rememberScope,
  formProblems,
  initialFormValues,
  JOB_BLOCK_EVENT,
  menuSections,
  optionsForStart,
  orderedBlocks,
  rememberOptions,
  seriesScales,
  snapNumber,
  sortedFindings,
  startRefusal,
  type ActionOption,
  type BlockEvent,
  type MenuAction,
  type OptionMemory,
} from '../pluginActions';
import { JOB_RESULT_EVENT, PluginAnalysisStore, choiceListKey } from '../pluginAnalysis';
import { actionsMenu } from './helpers/actionsMenuFakes';
import { fakeHost, jobResult, readPlugin } from './helpers/pluginAnalysisFakes';

const menu = actionsMenu().menu!;
const layers = menu.actions.find((action) => action.id === 'layers.check')!;
const rollback = menu.actions.find((action) => action.id === 'models.rollback')!;
const profiles = { printer: 'printer-1', resin: 'resin-1' };

function memory(): OptionMemory & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return { data, getItem: (key) => data.get(key) ?? null, setItem: (key, value) => { data.set(key, value); } };
}

test('menu sections: groups and actions by order, empty groups left out', () => {
  const sections = menuSections(menu);
  assert.deepEqual(sections.map((section) => section.group.id), ['check', 'data']);
  assert.deepEqual(sections[0].actions.map((action) => action.id), ['geometry.check', 'layers.check', 'future.thing']);
});

test('a fresh form takes defaults and the active printer profile', () => {
  const values = initialFormValues('p.one', layers, profiles, memory());
  assert.equal(values.detail, 'normal');
  assert.equal(values['peel-limit'], false);
  assert.deepEqual(values.printer, { source: 'host.printer', id: 'printer-1' });
  assert.deepEqual(formProblems(layers, values), {});
});

test('hidden options are neither checked nor sent', () => {
  const values = { ...initialFormValues('p.one', layers, profiles, memory()), 'peel-limit-n': 'abc' };
  assert.deepEqual(formProblems(layers, values), {});
  assert.ok(!('peel-limit-n' in optionsForStart(layers, values)));
  const shown = { ...values, 'peel-limit': true };
  assert.ok(formProblems(layers, shown)['peel-limit-n']);
  assert.equal(optionsForStart(layers, { ...shown, 'peel-limit-n': 40 })['peel-limit-n'], 40);
});

test('numbers snap onto the step grid within min..max', () => {
  const option = layers.options.find((entry) => entry.id === 'peel-limit-n') as Extract<ActionOption, { type: 'number' }>;
  assert.equal(snapNumber(option, 12.4), 12);
  assert.equal(snapNumber(option, 900), 500);
  assert.equal(snapNumber(option, -3), 1);
});

test('remembered options come back, broken ones fall back to the default, reset forgets', () => {
  const store = memory();
  rememberOptions('p.one', layers, { detail: 'fast', 'peel-limit': true, passes: 7, printer: { source: 'host.printer', id: 'other' } }, store);
  let values = initialFormValues('p.one', layers, profiles, store);
  assert.equal(values.detail, 'fast');
  assert.equal(values['peel-limit'], true);
  assert.equal(values.passes, 7);
  assert.deepEqual(values.printer, { source: 'host.printer', id: 'printer-1' }, 'host profiles always follow the active one');

  // The plugin narrows its declaration: 7 no longer fits, `fast` is gone, the toggle becomes a choice.
  const narrowed: MenuAction = {
    ...layers,
    options: layers.options.map((option) => {
      if (option.id === 'passes') return { ...option, max: 5 } as ActionOption;
      if (option.id === 'detail') return { ...option, choices: [{ value: 'normal', label: { en: 'N', de: 'N' } }, { value: 'fine', label: { en: 'F', de: 'F' } }] } as ActionOption;
      if (option.id === 'peel-limit') return { id: 'peel-limit', type: 'choice', default: 'off', label: option.label, choices: [{ value: 'off', label: option.label }, { value: 'on', label: option.label }] } as ActionOption;
      return option;
    }),
  };
  values = initialFormValues('p.one', narrowed, profiles, store);
  assert.equal(values.passes, 2);
  assert.equal(values.detail, 'normal');
  assert.equal(values['peel-limit'], 'off');

  forgetOptions('p.one', layers.id, store);
  assert.equal(initialFormValues('p.one', layers, profiles, store).detail, 'normal');
});

test('text options with remember:false are not stored; plugin.list profiles are', () => {
  const store = memory();
  const secret: MenuAction = { ...layers, options: [{ id: 'note', type: 'text', maxLength: 20, default: '', remember: false, label: { en: 'N', de: 'N' } }] };
  rememberOptions('p.one', secret, { note: 'private words' }, store);
  assert.ok(!(store.data.get('ai-analysis-options-v1') ?? '').includes('private words'));
  rememberOptions('p.one', rollback, { model: { source: 'plugin.list', id: 'Model:A-1' } }, store);
  assert.deepEqual(initialFormValues('p.one', rollback, profiles, store).model, { source: 'plugin.list', id: 'Model:A-1' });
});

test('host refusals map to codes', () => {
  assert.deepEqual(startRefusal('invalid-options: option \'passes\' must be within 1..9'), { code: 'invalid-options', detail: 'option \'passes\' must be within 1..9' });
  assert.equal(startRefusal('unknown-action: \'x\'').code, 'unknown-action');
  assert.equal(startRefusal('actions-manifest-invalid: groups missing').code, 'actions-manifest-invalid');
  assert.equal(startRefusal('invalid-attachment: at most 1 attachment').code, 'invalid-attachment');
  assert.equal(startRefusal("action 'x' is locked: why").code, 'locked');
  assert.equal(startRefusal("a job of 'p' is already running").code, 'busy');
  assert.equal(startRefusal("plugin 'p' cannot run a job: revoked").code, 'blocked');
  assert.equal(startRefusal(new Error('boom')).code, 'other');
});

test('blocks by order then arrival; findings by severity', () => {
  const events: BlockEvent[] = [
    { jobId: 'j', index: 0, block: { type: 'text', id: 'a', paragraphs: [] } },
    { jobId: 'j', index: 1, block: { type: 'text', id: 'b', order: 1, paragraphs: [] } },
    { jobId: 'j', index: 2, block: { type: 'text', id: 'c', paragraphs: [] } },
  ];
  assert.deepEqual(orderedBlocks(events).map((event) => event.block.id), ['b', 'a', 'c']);
  const findings = sortedFindings([
    { severity: 'info', code: 'i', text: { en: 'i', de: 'i' } },
    { severity: 'error', code: 'e', text: { en: 'e', de: 'e' } },
    { severity: 'warning', code: 'w', text: { en: 'w', de: 'w' } },
  ]);
  assert.deepEqual(findings.map((item) => item.code), ['e', 'w', 'i']);
});

async function actionStore(extra: Record<string, (args?: Record<string, unknown>) => unknown> = {}) {
  const fake = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: true, applicable: true, capabilities: ['sceneRead'] }),
    plugin_actions_menu: () => actionsMenu(),
    plugin_action_start: () => ({ jobId: 'job-a', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    ...extra,
  });
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  await store.refreshPlugins();
  return { store, ...fake };
}

test('the store loads the menu and runs an action; its blocks come with the result', async () => {
  const { store, calls, fire } = await actionStore();
  assert.equal(store.getState().menu?.view?.state, 'ok');
  await store.startAction('r.one', layers, { detail: 'fast' }, { kind: 'all' }, 'de');
  const start = calls.find((call) => call.command === 'plugin_action_start');
  assert.deepEqual(start?.args, { pluginId: 'r.one', start: { actionId: 'layers.check', options: { detail: 'fast' }, scope: { kind: 'all' }, includeHidden: false, locale: 'de', attachments: [] } });
  assert.equal(store.getState().job?.actionId, 'layers.check');
  fire(JOB_BLOCK_EVENT, { jobId: 'job-a', index: 0, block: { type: 'text', id: 't1', paragraphs: [{ en: 'Hi', de: 'Hallo' }] } });
  fire(JOB_BLOCK_EVENT, { jobId: 'other', index: 0, block: { type: 'text', id: 'x', paragraphs: [] } });
  fire(JOB_RESULT_EVENT, jobResult('job-a', { blocks: { shown: 1, hidden: 0, invalid: 0 } }));
  const result = store.getState().result;
  assert.equal(result?.actionId, 'layers.check');
  assert.deepEqual(result?.blockEvents?.map((event) => event.block.id), ['t1']);
});

test('startAction hands the chosen attachment to the host unchanged', async () => {
  const { store, calls } = await actionStore();
  const attachment = { kind: 'printSettings' as const, printer: { name: 'P' }, resin: { name: 'R' } };
  await store.startAction('r.one', layers, { detail: 'fast' }, { kind: 'all' }, 'en', [attachment]);
  const start = calls.find((call) => call.command === 'plugin_action_start')?.args as { start: { attachments: unknown[] } };
  assert.deepEqual(start.start.attachments, [attachment]);
});

test('print settings attachment: none without a printer, refused above 64 KiB', () => {
  assert.equal(printSettingsAttachment(null), null);
  const small = printSettingsAttachment({ printer: { name: 'P' }, resin: {} });
  assert.deepEqual(small, { kind: 'printSettings', printer: { name: 'P' }, resin: {} });
  assert.equal(printSettingsAttachment({ printer: { name: 'x'.repeat(MAX_ATTACHMENT_BYTES) }, resin: {} }), null);
  assert.equal(acceptsPrintSettings({ ...layers, accepts: ['printSettings'] } as MenuAction), true);
  assert.equal(acceptsPrintSettings(layers), false);
});

test('the chosen scope is kept per plugin and action until reset', () => {
  const other = layers.scopes.find((kind) => kind !== layers.defaultScope)!;
  assert.ok(other);
  assert.equal(rememberedScope('r.one', layers), layers.defaultScope);
  rememberScope('r.one', 'layers.check', other);
  assert.equal(rememberedScope('r.one', layers), other);
  assert.equal(rememberedScope('r.two', layers), layers.defaultScope);
  forgetScope('r.one', 'layers.check');
  assert.equal(rememberedScope('r.one', layers), layers.defaultScope);
});

test('a refused start says why and keeps no job', async () => {
  const { store } = await actionStore({ plugin_action_start: () => { throw new Error('invalid-options: option \'passes\' must be within 1..9'); } });
  await store.startAction('r.one', layers, { passes: 99 }, { kind: 'all' }, 'en');
  assert.equal(store.getState().job, null);
  const notice = store.getState().notice;
  assert.equal(notice?.kind, 'refused');
  assert.equal(notice?.kind === 'refused' ? notice.code : null, 'invalid-options');
});

test('a sceneless action needs no read permission', async () => {
  const { store, calls } = await actionStore({ plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: false, applicable: true, capabilities: ['sceneRead'] }) });
  const before = calls.filter((call) => call.command === 'plugin_read_permission_get').length;
  await store.startAction('r.one', rollback, { model: null }, undefined, 'en');
  assert.equal(calls.filter((call) => call.command === 'plugin_read_permission_get').length, before);
  assert.ok(calls.some((call) => call.command === 'plugin_action_start'));
});

test('plugin.list: loading, entries, failure; an input run clears the lists', async () => {
  let n = 0;
  const { store, fire } = await actionStore({ plugin_choices_start: () => ({ jobId: `c-${++n}`, hostSessionId: 'hs' }) });
  const key = choiceListKey('models.rollback', 'model');
  const loading = store.loadChoices('r.one', 'models.rollback', 'model', 'en');
  assert.equal(store.getState().choiceLists[key]?.status, 'loading');
  await loading;
  fire(JOB_BLOCK_EVENT, { jobId: 'c-1', index: 0, block: { type: 'choices', id: 'c', items: [{ value: 'Model:A-1', label: { en: 'A', de: 'A' } }] } });
  fire(JOB_RESULT_EVENT, jobResult('c-1', { summary: { ...jobResult('c-1').summary!, status: 'ok', warnings: [] }, sceneRevision: null }));
  assert.deepEqual(store.getState().choiceLists[key], { status: 'ready', items: [{ value: 'Model:A-1', label: { en: 'A', de: 'A' } }] });

  await store.loadChoices('r.one', 'models.rollback', 'model', 'en', true);
  fire(JOB_RESULT_EVENT, jobResult('c-2', { outcome: 'failed', summary: undefined, failure: { kind: 'timeout', message: '15 s' } }));
  assert.equal(store.getState().choiceLists[key]?.status, 'error');

  await store.startAction('r.one', rollback, { model: null }, undefined, 'en');
  store.getState().choiceLists[key] = { status: 'ready', items: [] };
  fire(JOB_RESULT_EVENT, jobResult('job-a'));
  assert.deepEqual(store.getState().choiceLists, {});
});

test('a v1 plugin keeps its menu-less state', async () => {
  const { store } = await actionStore({ plugin_actions_menu: () => ({ state: 'none', problems: [], hostFeatures: ['actions2'] }) });
  assert.equal(store.getState().menu?.view?.state, 'none');
});

test('the same block twice counts once; a result for no job leaves nothing behind for the next start', async () => {
  const { store, fire } = await actionStore();
  fire(JOB_RESULT_EVENT, jobResult('job-a', { summary: { ...jobResult('job-a').summary!, title: 'stale' } }));
  await store.startAction('r.one', layers, {}, { kind: 'all' }, 'en');
  assert.ok(store.getState().job, 'a stray result does not end the new job');
  const block = { jobId: 'job-a', index: 0, block: { type: 'text', id: 't1', paragraphs: [] } };
  fire(JOB_BLOCK_EVENT, block);
  fire(JOB_BLOCK_EVENT, block);
  fire(JOB_RESULT_EVENT, jobResult('job-a'));
  assert.equal(store.getState().result?.blockEvents?.length, 1);
  assert.notEqual(store.getState().result?.summary?.title, 'stale');
});

test("series: one scale per unit, the same unit shares one, thresholds widen their own line's scale", () => {
  const line = (key: string, unit: string | undefined, values: (number | null)[]) => ({ key, label: { en: key, de: key }, unit, values });
  const { scales, scaleOfLine } = seriesScales({
    type: 'series',
    x: { kind: 'layer', label: { en: 'L', de: 'S' } },
    lines: [line('area', 'mm2', [100, 200, null]), line('peel', 'n', [3, 9, 5]), line('area2', 'mm2', [50, 150, 120]), line('flat', 'pct', [7, 7])],
    thresholds: [{ lineKey: 'peel', value: 12, rating: 'warn' }, { lineKey: 'gone', value: 1e9 }],
  });
  assert.deepEqual(scales.map((scale) => scale.unit), ['mm2', 'n', 'pct']);
  assert.deepEqual(scaleOfLine, { area: 0, peel: 1, area2: 0, flat: 2 });
  assert.deepEqual([scales[0].min, scales[0].max], [50, 200]);
  assert.deepEqual([scales[1].min, scales[1].max], [3, 12], 'the limit belongs to the newton scale');
  assert.deepEqual([scales[2].min, scales[2].max], [6, 8], 'a flat line gets a range');
});
