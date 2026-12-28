import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import path from 'node:path';

import {
  prepareReloadAfterPluginChange,
  secureSceneBeforePluginChange,
  settleWithin,
  shouldFlushBeforeReload,
  type PluginChangeSceneDeps,
} from '../pluginReloadSceneGuard';

function deps(over: Partial<PluginChangeSceneDeps> & { log?: string[] } = {}): PluginChangeSceneDeps {
  const log = over.log ?? [];
  return {
    hasUnsaved: over.hasUnsaved ?? (() => true),
    flush: over.flush ?? (async () => { log.push('flush'); return true; }),
    recoveryPromptEnabled: over.recoveryPromptEnabled ?? (() => true),
    launchedWithSceneFile: over.launchedWithSceneFile ?? (async () => false),
  };
}

test('nothing unsaved: clean, no autosave write, no question', async () => {
  const log: string[] = [];
  assert.deepEqual(await secureSceneBeforePluginChange(deps({ log, hasUnsaved: () => false })), { kind: 'clean' });
  assert.deepEqual(log, []);
});

test('unsaved and the autosave confirms the write: saved', async () => {
  const log: string[] = [];
  assert.deepEqual(await secureSceneBeforePluginChange(deps({ log })), { kind: 'saved' });
  assert.deepEqual(log, ['flush']);
});

test('a write already in flight is awaited, then the current state counts as secured', async () => {
  // flush waits for the running tick and then writes (forced run): slower, not a failure.
  const slow = () => new Promise<boolean>((resolve) => { setTimeout(() => resolve(true), 30); });
  assert.deepEqual(await secureSceneBeforePluginChange(deps({ flush: slow }), 1_000), { kind: 'saved' });
});

test('a write that does not finish in time counts as not secured', async () => {
  const hanging = () => new Promise<boolean>(() => {});
  assert.deepEqual(
    await secureSceneBeforePluginChange(deps({ flush: hanging }), 20),
    { kind: 'unsaved', reason: 'not-written' },
  );
});

test('autosave off or the write failed (flush false): not secured', async () => {
  assert.deepEqual(
    await secureSceneBeforePluginChange(deps({ flush: async () => false })),
    { kind: 'unsaved', reason: 'not-written' },
  );
});

test('a throwing flush counts as not written', async () => {
  assert.deepEqual(
    await secureSceneBeforePluginChange(deps({ flush: async () => { throw new Error('disk full'); } })),
    { kind: 'unsaved', reason: 'not-written' },
  );
});

test('restore prompt off: the reload would not offer it, so not secured', async () => {
  const log: string[] = [];
  assert.deepEqual(
    await secureSceneBeforePluginChange(deps({ log, recoveryPromptEnabled: () => false })),
    { kind: 'unsaved', reason: 'recovery-prompt-off' },
  );
  assert.deepEqual(log, []);
});

test('started with a scene file: the reload reopens it instead of offering recovery', async () => {
  assert.deepEqual(
    await secureSceneBeforePluginChange(deps({ launchedWithSceneFile: async () => true })),
    { kind: 'unsaved', reason: 'launched-with-file' },
  );
});

test('flush again before the reload only after a change to a secured or clean scene', () => {
  assert.equal(shouldFlushBeforeReload({ kind: 'saved' }, true, true), true);
  assert.equal(shouldFlushBeforeReload({ kind: 'clean' }, true, true), true);
  assert.equal(shouldFlushBeforeReload({ kind: 'saved' }, false, true), false);
  assert.equal(shouldFlushBeforeReload({ kind: 'saved' }, true, false), false);
  assert.equal(shouldFlushBeforeReload({ kind: 'unsaved', reason: 'not-written' }, true, true), false);
  assert.equal(shouldFlushBeforeReload(null, true, true), false);
});

test('the last write before the reload never hangs', async () => {
  const never = new Promise<boolean>(() => {});
  assert.equal(await settleWithin(never, 10, false), false);
  assert.equal(await settleWithin(Promise.resolve(true), 1000, false), true);
  assert.equal(await settleWithin(Promise.reject(new Error('x')), 1000, false), false);
});

// S2 gap (S4): clean or secured at the check, changed behind the reload window,
// last write fails: warn instead of reloading.
test('last write before the reload failed, threw or hung: warn, not reload', async () => {
  const log: string[] = [];
  const d = (flush: () => Promise<boolean>) => ({ hasUnsaved: () => true, flush });
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'clean' }, true, d(async () => false)), 'warn');
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'saved' }, true, d(async () => { throw new Error('x'); })), 'warn');
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'saved' }, true, d(() => new Promise<boolean>(() => {})), 10), 'warn');
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'clean' }, true, d(async () => { log.push('flush'); return true; })), 'reload');
  assert.deepEqual(log, ['flush']);
  // No write needed: reload without writing.
  const never = async () => { log.push('unexpected'); return false; };
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'saved' }, false, d(never)), 'reload');
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'unsaved', reason: 'not-written' }, true, d(never)), 'reload');
  assert.equal(await prepareReloadAfterPluginChange({ kind: 'clean' }, true, { hasUnsaved: () => false, flush: never }), 'reload');
  assert.deepEqual(log, ['flush']);
});

test('PluginsSettingsTab warns instead of reloading when the last write fails', () => {
  const source = readFileSync(path.join(process.cwd(), 'src/components/settings/PluginsSettingsTab.tsx'), 'utf8');
  const body = source.slice(source.indexOf('const reloadAfterPluginChange'), source.indexOf('React.useEffect(() => {\n    if (!reloadRequired)'));
  assert.match(body, /prepareReloadAfterPluginChange\(/);
  assert.match(body, /decision === 'reload'\) \{\s+reloadDragonFruit\(\);\s+return;/);
  assert.match(body, /setReloadRequired\(false\);\s+setSceneRisk\(\{ reason: 'not-written'/);
  assert.match(source, /onCancel=\{cancelSceneRisk\}/);
});

// Wiring: the tab runs every plugin change through the guard and every reload path
// through the final flush; nothing calls the bare reload any more.
test('PluginsSettingsTab routes import, removal and every reload through the guard', () => {
  const source = readFileSync(path.join(process.cwd(), 'src/components/settings/PluginsSettingsTab.tsx'), 'utf8');
  assert.match(source, /runWithSceneGuard\(runSideloadInstall\)/);
  assert.match(source, /runWithSceneGuard\(\(\) => runRemoveSideload\(target, deleteData\)\)/);
  const bareReloads = source.match(/^\s+reloadDragonFruit\(\);/gm) ?? [];
  assert.equal(bareReloads.length, 1, 'only reloadAfterPluginChange calls reloadDragonFruit');
  assert.doesNotMatch(source, /=\{reloadDragonFruit\}/);
  // Repository plugins change no native code and do not reload.
  assert.doesNotMatch(source.slice(source.indexOf('const handleInstallFromPreview')), /setReloadRequired\(true\)/);
});

// Recovery after the reload: page.tsx clears the autosave only after a save,
// restore, discard or a clean exit, never on start-up or on an empty scene.
test('page.tsx offers an unclean autosave on start-up and does not clear it there', () => {
  const page = readFileSync(path.join(process.cwd(), 'src/app/page.tsx'), 'utf8');
  assert.match(page, /const candidate = await resolveAutosaveRecovery\(\);\s*if \(!cancelled && candidate && !candidate\.clean\)/);
  const emptySceneEffect = page.slice(page.indexOf('if (scene.models.length !== 0) return;'), page.indexOf('}, [markSceneSaveBaseline, scene.models.length]);'));
  assert.ok(emptySceneEffect.length > 0);
  assert.doesNotMatch(emptySceneEffect, /clearAutosave|deleteAutosaveSidecar/);
});
