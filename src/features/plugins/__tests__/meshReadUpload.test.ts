import test from 'node:test';
import assert from 'node:assert/strict';
import { BufferGeometry, Float32BufferAttribute } from 'three';
import type { TauriCoreModule } from '@/utils/tauriMeshBridge';
import { uploadMesh, type MeshRequest } from '../meshReadUpload';
import type { SceneReadSnapshot } from '../sceneReadSnapshot';

const request: MeshRequest = { requestId: 'r', jobId: 'j', want: 'mesh', modelId: 'm', fingerprint: 'a' };

for (const mode of ['index', 'flat', 'stale', 'changed', 'cancel', 'late', 'failure']) {
  test('mesh store ' + mode, async () => {
    const geometry = new BufferGeometry();
    geometry.setAttribute('position', new Float32BufferAttribute([1,2,3,4,5,6,7,8,9], 3));
    if (mode === 'index') geometry.setIndex([2,0,1]);
    const controller = new AbortController();
    const calls: string[] = [];
    let fingerprint = mode === 'stale' ? 'b' : 'a';
    const build = () => ({ fingerprint, scene: { models: [
      { modelId: 'm', geometryRevision: 7, triangleCount: 1 },
    ] } }) as SceneReadSnapshot;
    const core: TauriCoreModule = {
      listen: async () => () => {},
      async invoke<T>(name: string, args?: unknown) {
        calls.push(name);
        if (name === 'mesh_store_begin') return 'id' as T;
        if (name === 'mesh_store_append') {
          if (mode === 'failure') throw new Error('test');
          assert.deepEqual([...new Float32Array((args as Uint8Array).buffer)],
            mode === 'index' ? [7,8,9,1,2,3,4,5,6] : [1,2,3,4,5,6,7,8,9]);
          if (mode === 'cancel') controller.abort();
          if (mode === 'changed') fingerprint = 'b';
        }
        if (name === 'mesh_store_finish') return { meshId: 'id', bytes: 36 } as T;
        return 0 as T;
      },
    };
    let replies = 0;
    await uploadMesh(request, build, () => geometry, controller.signal, async (text) => {
      replies++;
      const body = JSON.parse(text);
      if (mode === 'changed' || mode === 'stale') assert.equal(body.error.code, 'stale-revision');
      else if (mode === 'failure' || mode === 'cancel') assert.equal(body.error.code, 'internal');
      else assert.deepEqual(body.mesh, { meshId: 'id', geometryRevision: 7, triangleCount: 1 });
      return mode === 'late' ? 'discarded' : 'accepted';
    }, async () => core);
    assert.equal(replies, 1);
    assert.equal(calls.includes('mesh_store_drop'), ['changed','cancel','late','failure'].includes(mode));
    if (mode === 'stale') assert.deepEqual(calls, []);
  });
}
