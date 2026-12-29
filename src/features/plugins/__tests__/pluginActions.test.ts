import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import test from 'node:test';

import {
  actionAvailability,
  ChoicesCache,
  JOB_BLOCK_EVENT,
  listenBlocks,
  loadActionsMenu,
  optionProblem,
  pickText,
  startAction,
  startChoices,
  visibleOptions,
  type ActionOption,
  type MenuAction,
} from '../pluginActions';
import { fakeHost } from './helpers/pluginAnalysisFakes';

const FIXTURES = path.join(process.cwd(), 'docs', 'dev', 'plugins-sdk', 'fixtures', 'actions2');
const fixture = (name: string) => JSON.parse(readFileSync(path.join(FIXTURES, name), 'utf8'));

/** A raw manifest item as the host's menu would carry it. */
function asMenuAction(item: Record<string, unknown>): MenuAction {
  return { needs: [], accepts: [], timeoutS: 1800, order: 0, icon: 'dot', ...item } as unknown as MenuAction;
}

function action(id: string): MenuAction {
  const items = fixture('menu_valid.json').actions.items as Record<string, unknown>[];
  return asMenuAction(items.find((item) => item.id === id)!);
}

/** The host's options check, from the mirrored rules. */
function check(target: MenuAction, values: Record<string, unknown>): boolean {
  const resolved: Record<string, unknown> = {};
  for (const option of visibleOptions(target, values)) {
    const value = option.id in values ? values[option.id] : (option as ActionOption & { default?: unknown }).default ?? null;
    if (optionProblem(option, value) !== null) return false;
    resolved[option.id] = value;
  }
  return true;
}

test('the option rules agree with every shared options fixture', () => {
  const cases = (fixture('index.json') as { file: string; kind: string; expect: string }[]).filter((c) => c.kind === 'options');
  assert.ok(cases.length >= 10);
  for (const entry of cases) {
    const data = fixture(entry.file);
    const values = Array.isArray(data.options) ? null : data.options;
    const got = values === null ? 'invalid' : check(action(data.action), values) ? 'valid' : 'invalid';
    assert.equal(got, entry.expect, entry.file);
  }
});

test('visibleIf hides dependent options', () => {
  const geometry = action('geometry.check');
  assert.ok(!visibleOptions(geometry, {}).some((option) => option.id === 'limit-n'));
  assert.ok(visibleOptions(geometry, { limit: true }).some((option) => option.id === 'limit-n'));
});

test('texts follow the UI language with English as fallback', () => {
  assert.equal(pickText({ en: 'Overview', de: 'Übersicht' }, 'de-DE'), 'Übersicht');
  assert.equal(pickText({ en: 'Overview', de: 'Übersicht' }, 'fr'), 'Overview');
  assert.equal(pickText(undefined, 'de'), '');
});

test('availability: sceneless actions need no read permission', () => {
  const rights = { sceneRead: false, meshRead: false };
  assert.deepEqual(actionAvailability(action('feedback.add'), rights, false), { startable: true });
  assert.deepEqual(actionAvailability(action('geometry.check'), rights, true), { startable: false, reason: 'permission' });
  assert.deepEqual(actionAvailability(action('geometry.check'), { sceneRead: true, meshRead: true }, false), { startable: false, reason: 'no-models' });
  assert.deepEqual(actionAvailability({ ...action('geometry.check'), locked: 'x' }, rights, true), { startable: false, reason: 'locked' });
});

test('commands and the block event use the host names', async () => {
  const { host, calls, fire } = fakeHost({
    plugin_actions_menu: () => ({ state: 'none', problems: [], hostFeatures: ['actions2'] }),
    plugin_action_start: () => ({ jobId: 'j1', hostSessionId: 'hs' }),
    plugin_choices_start: () => ({ jobId: 'j2', hostSessionId: 'hs' }),
  });
  assert.equal((await loadActionsMenu('p', host)).state, 'none');
  await startAction('p', { actionId: 'a', options: { x: 1 }, locale: 'de' }, host);
  await startChoices('p', 'a', 'o', 'en', host);
  assert.deepEqual(calls.map((call) => call.command), ['plugin_actions_menu', 'plugin_action_start', 'plugin_choices_start']);
  assert.deepEqual(calls[1].args, { pluginId: 'p', start: { actionId: 'a', options: { x: 1 }, locale: 'de' } });
  const seen: number[] = [];
  const stop = await listenBlocks('j1', (event) => seen.push(event.index), host);
  fire(JOB_BLOCK_EVENT, { jobId: 'other', index: 9, block: {} });
  fire(JOB_BLOCK_EVENT, { jobId: 'j1', index: 0, block: { type: 'text', id: 't', paragraphs: [] } });
  stop();
  assert.deepEqual(seen, [0]);
});

test('choice lists stay until an input/history run or a refresh', () => {
  const cache = new ChoicesCache();
  const items = [{ value: 'a', label: { en: 'A', de: 'A' } }];
  cache.set('p', 'act', 'opt', items);
  cache.set('q', 'act', 'opt', items);
  cache.noteRun('p', { category: 'analysis' });
  assert.deepEqual(cache.get('p', 'act', 'opt'), items);
  cache.noteRun('p', { category: 'input' });
  assert.equal(cache.get('p', 'act', 'opt'), undefined);
  assert.deepEqual(cache.get('q', 'act', 'opt'), items, 'other plugins keep theirs');
  cache.refresh('q');
  assert.equal(cache.get('q', 'act', 'opt'), undefined);
});
