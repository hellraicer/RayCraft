import assert from 'node:assert/strict';
import test from 'node:test';

import {
  describeJobResult,
  JOB_PROGRESS_EVENT,
  JOB_RESULT_EVENT,
  PluginAnalysisStore,
  SCENE_REQUEST_EVENT,
  startSceneReadBridge,
} from '../pluginAnalysis';
import { SceneReadError } from '../sceneReadSnapshot';
import { fakeHost, jobResult as result, readPlugin } from './helpers/pluginAnalysisFakes';

test('only proto-3 plugins that declare sceneRead are offered', async () => {
  const { host } = fakeHost({
    sideloaded_plugin_list: () => [
      readPlugin('r.one'),
      readPlugin('old.proto2', { manifest: { ...readPlugin('x').manifest, id: 'old.proto2', entry: { kind: 'process', proto: 2, transport: 'pipe' } } }),
      readPlugin('encoder', { manifest: { ...readPlugin('x').manifest, id: 'encoder', capabilities: ['slicerEncoder'] } }),
    ],
  });
  const store = new PluginAnalysisStore(host);
  await store.refreshPlugins();
  assert.deepEqual(store.getState().plugins.map((plugin) => plugin.id), ['r.one']);
});

test('without permission the button does not start a job and says why', async () => {
  const { host, calls } = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: false, applicable: true, capabilities: ['sceneRead'] }),
  });
  const store = new PluginAnalysisStore(host);
  await store.refreshPlugins();
  await store.start('r.one');
  assert.equal(store.getState().job, null);
  assert.deepEqual(store.getState().notice, { kind: 'permission', pluginName: 'Reader r.one' });
  assert.ok(!calls.some((call) => call.command === 'plugin_job_start'));
});

test('a plugin the host blocks names its reason and never starts', async () => {
  const { host, calls } = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one', { disabledReason: "hostApi 2 (this RayCraft serves up to 1); the package needs a newer RayCraft" })],
  });
  const store = new PluginAnalysisStore(host);
  await store.refreshPlugins();
  await store.start('r.one');
  assert.equal(store.getState().notice?.kind, 'notApplicable');
  assert.ok(!calls.some((call) => call.command === 'plugin_job_start' || call.command === 'plugin_read_permission_get'));
});

test('a job runs, reports progress, can be cancelled and ends with its result', async () => {
  const { host, calls, fire } = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: true, applicable: true, capabilities: ['sceneRead'] }),
    plugin_job_start: () => ({ jobId: 'job-1', hostSessionId: 'hs' }),
    plugin_job_active: () => null,
    plugin_job_cancel: () => true,
  });
  const store = new PluginAnalysisStore(host);
  await store.attach();
  await store.refreshPlugins();
  await store.start('r.one');
  assert.equal(store.getState().job?.jobId, 'job-1');
  fire(JOB_PROGRESS_EVENT, { jobId: 'job-1', done: 1, total: 3 });
  fire(JOB_PROGRESS_EVENT, { jobId: 'other', done: 9, total: 9 });
  assert.deepEqual(store.getState().job?.progress, { done: 1, total: 3 });
  await store.start('r.one');
  assert.equal(calls.filter((call) => call.command === 'plugin_job_start').length, 1, 'one job at a time');
  await store.cancel();
  assert.equal(store.getState().job?.cancelling, true);
  assert.deepEqual(calls.find((call) => call.command === 'plugin_job_cancel')?.args, { jobId: 'job-1' });
  fire(JOB_RESULT_EVENT, result('job-1', { outcome: 'cancelled', summary: undefined }));
  assert.equal(store.getState().job, null);
  assert.equal(describeJobResult(store.getState().result!).kind, 'cancelled');
});

test('a result that arrives before plugin_job_start answers is not lost', async () => {
  let fireLater: (() => void) | null = null;
  const fake = fakeHost({
    sideloaded_plugin_list: () => [readPlugin('r.one')],
    plugin_read_permission_get: () => ({ pluginId: 'r.one', granted: true, applicable: true, capabilities: ['sceneRead'] }),
    plugin_job_active: () => null,
    plugin_job_start: () => {
      fireLater?.();
      return { jobId: 'job-2', hostSessionId: 'hs' };
    },
  });
  fireLater = () => fake.fire(JOB_RESULT_EVENT, result('job-2', { stale: true }));
  const store = new PluginAnalysisStore(fake.host);
  await store.attach();
  await store.refreshPlugins();
  await store.start('r.one');
  assert.equal(store.getState().job, null);
  assert.equal(store.getState().result?.stale, true);
});

test('unknown failure codes are a general failure; host failures keep their kind', () => {
  const unknown = describeJobResult(result('j', {
    summary: { ...result('j').summary!, status: 'failed', code: 'gpu-melted', codeKnown: false },
  }));
  assert.equal(unknown.kind, 'failed');
  assert.ok(unknown.kind === 'failed' && unknown.codeUnknown);
  const crash = describeJobResult(result('j', { outcome: 'failed', summary: undefined, failure: { kind: 'crash', message: 'exit 3' } }));
  assert.deepEqual(crash, { kind: 'hostFailure', failureKind: 'crash', message: 'exit 3' });
});

test('the scene bridge answers every request exactly once, errors included', async () => {
  const { host, calls, fire } = fakeHost({ plugin_scene_answer: () => 'accepted' });
  let mode: 'ok' | 'pending' | 'throw' = 'ok';
  const stop = await startSceneReadBridge(() => {
    if (mode === 'pending') throw new SceneReadError('geometry-pending', 'loading');
    if (mode === 'throw') throw new Error('unexpected');
    return { fingerprint: 'f1', scene: { models: [] } as never };
  }, host);
  fire(SCENE_REQUEST_EVENT, { requestId: 'r1', jobId: 'j', want: 'scene' });
  mode = 'pending';
  fire(SCENE_REQUEST_EVENT, { requestId: 'r2', jobId: 'j', want: 'scene' });
  mode = 'throw';
  fire(SCENE_REQUEST_EVENT, { requestId: 'r3', jobId: 'j', want: 'fingerprint' });
  await new Promise((resolve) => setTimeout(resolve, 0));
  const answers = calls.filter((call) => call.command === 'plugin_scene_answer');
  assert.deepEqual(answers.map((call) => call.args?.requestId), ['r1', 'r2', 'r3']);
  const payloads = answers.map((call) => JSON.parse(String(call.args?.payload)));
  assert.equal(payloads[0].fingerprint, 'f1');
  assert.equal(payloads[1].error.code, 'geometry-pending');
  assert.equal(payloads[2].error.code, 'internal');
  stop();
});
