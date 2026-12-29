import type { BufferGeometry } from 'three';
import { beginNativeUpload, dropNativeMeshes } from '@/utils/nativeMeshStore';
import { loadTauriCore, type TauriCoreModule } from '@/utils/tauriMeshBridge';
import { SceneReadError, type SceneReadSnapshot } from './sceneReadSnapshot';

export type MeshRequest = {
  requestId: string; jobId: string; want: 'mesh'; modelId: string; fingerprint: string;
};

const verticesPerChunk = 3 * Math.floor((16 * 1024 * 1024) / 36);

export async function uploadMesh(
  request: MeshRequest,
  build: () => SceneReadSnapshot,
  geometryOf: (id: string) => BufferGeometry | undefined,
  signal: AbortSignal,
  reply: (payload: string) => Promise<string>,
  getCore: () => Promise<TauriCoreModule | null> = loadTauriCore,
) {
  let release: (() => Promise<void>) | undefined;
  let payload: string;
  try {
    signal.throwIfAborted();
    const snapshot = build();
    const check = (fingerprint: string) => {
      if (fingerprint !== request.fingerprint) throw new SceneReadError('stale-revision', 'Scene changed');
    };
    check(snapshot.fingerprint);
    const model = snapshot.scene.models.find((m) => m.modelId === request.modelId);
    if (!model) throw new SceneReadError('unknown-model', 'Unknown model');
    const geometry = geometryOf(request.modelId);
    const attr = geometry?.getAttribute('position');
    if (!attr) throw new SceneReadError('geometry-pending', 'Geometry not ready');
    const positions = attr.array;
    const index = geometry?.getIndex()?.array;
    const count = index?.length ?? attr.count;
    if (attr.itemSize !== 3 || count !== model.triangleCount * 3) throw new Error('Invalid triangle buffer');
    const core = await getCore();
    if (!core) throw new Error('Mesh store unavailable');
    signal.throwIfAborted();
    const upload = await beginNativeUpload(core, count * 12);
    release = () => dropNativeMeshes(core, [upload.meshId]);
    const buffer = new Float32Array(Math.min(count, verticesPerChunk) * 3);
    for (let start = 0; start < count; start += verticesPerChunk) {
      signal.throwIfAborted();
      const size = Math.min(verticesPerChunk, count - start);
      if (!index) {
        buffer.set(positions.subarray(start * 3, (start + size) * 3));
      } else {
        for (let i = 0; i < size; i += 1) {
          const src = index[start + i] * 3;
          if (src + 2 >= positions.length) throw new Error('Invalid vertex index');
          buffer[i * 3] = positions[src];
          buffer[i * 3 + 1] = positions[src + 1];
          buffer[i * 3 + 2] = positions[src + 2];
        }
      }
      await upload.append(new Uint8Array(buffer.buffer, 0, size * 12));
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
    }
    signal.throwIfAborted();
    const finished = await upload.finish();
    signal.throwIfAborted();
    check(build().fingerprint);
    if (finished.bytes !== count * 12) throw new Error('Incomplete mesh');
    payload = JSON.stringify({
      fingerprint: snapshot.fingerprint,
      mesh: { meshId: finished.meshId, geometryRevision: model.geometryRevision, triangleCount: model.triangleCount },
    });
  } catch (error) {
    const code = error instanceof SceneReadError ? error.code : 'internal';
    payload = JSON.stringify({ error: { code, message: 'Mesh upload failed: ' + code } });
  }
  try {
    if (await reply(payload) === 'accepted') {
      if (!JSON.parse(payload).error) release = undefined;
    }
  } finally {
    await release?.();
  }
}
