import assert from 'node:assert/strict';
import { resolveObjectURL } from 'node:buffer';
import test from 'node:test';
import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import type { HollowingPanelState } from '@/features/hollowing';
import type { HollowPreviewCacheEntry, HollowingSourceEntry } from '@/features/hollowing/hollowingPreviewTypes';
import type { HolePunchPanelState } from '@/features/hole-punching/HolePunchPanel';
import type { HolePunchPlacementState } from '@/features/hole-punching/holePunchGeometry';
import { useHolePunchManager } from '@/features/hole-punching/useHolePunchManager';
import { useSceneCollectionManager } from '@/features/scene/useSceneCollectionManager';
import { useTransformManager } from '@/features/transform/useTransformManager';
import { clearHistory, getUndoCount, redo, undo } from '@/history/historyStore';
import { renderWithProviders, settle } from '@/utils/__tests__/helpers/renderDom';
import { snapshotGeometryPositions } from '@/utils/geometrySnapshot';

type Scene = ReturnType<typeof useSceneCollectionManager>;
type HolePunch = ReturnType<typeof useHolePunchManager>;

const CUBE_STL = `solid cube
${[
  [[0, 0, 0], [10, 0, 0], [10, 10, 0]], [[0, 0, 0], [10, 10, 0], [0, 10, 0]],
  [[0, 0, 10], [10, 10, 10], [10, 0, 10]], [[0, 0, 10], [0, 10, 10], [10, 10, 10]],
  [[0, 0, 0], [10, 0, 10], [10, 0, 0]], [[0, 0, 0], [0, 0, 10], [10, 0, 10]],
  [[0, 10, 0], [10, 10, 0], [10, 10, 10]], [[0, 10, 0], [10, 10, 10], [0, 10, 10]],
  [[0, 0, 0], [0, 10, 0], [0, 10, 10]], [[0, 0, 0], [0, 10, 10], [0, 0, 10]],
  [[10, 0, 0], [10, 10, 10], [10, 10, 0]], [[10, 0, 0], [10, 0, 10], [10, 10, 10]],
].map((tri) => `facet normal 0 0 0
outer loop
${tri.map((v) => `vertex ${v.join(' ')}`).join('\n')}
endloop
endfacet`).join('\n')}
endsolid cube
`;

// The importer reads the dropped file back through a `blob:` URL, which happy-dom's fetch
// refuses; the URL is Node's, so Node can resolve it.
const domFetch = globalThis.fetch;
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
  const blob = url.startsWith('blob:') ? resolveObjectURL(url) : undefined;
  return blob ? new Response(await blob.arrayBuffer()) : domFetch(input, init);
}) as typeof fetch;

const DEFAULT_HOLLOWING: HollowingPanelState = {
  mode: 'cavity',
  voxelSizeMm: 0.65,
  shellThicknessMm: 2,
  infillMode: 'lattice',
  infillCellMm: 4.2426,
  infillBeamRadiusMm: 0.35,
  openFace: 'z_max',
};
const DEFAULT_HOLE_PUNCH: HolePunchPanelState = { radiusMm: 2, depthMm: 3, depthMode: 'manual' };

type Mounted = { scene: Scene; holePunch: HolePunch };

/** Toasts the hook showed; the first test fails on any, the hollowing test reads them. */
const operationErrors: string[] = [];

function Probe({ onRender }: { onRender: (mounted: Mounted) => void }) {
  const scene = useSceneCollectionManager();
  const transformMgr = useTransformManager({ geom: scene.geom, activeModel: scene.activeModel ?? null });
  const [hollowingState, setHollowingState] = useState(DEFAULT_HOLLOWING);
  const [isShellOpenFaceSelected, setIsShellOpenFaceSelected] = useState(true);
  const [hollowingDraftEnabled, setHollowingDraftEnabled] = useState(false);
  const [, setPendingModifierResetAction] = useState<'hollowing' | 'hole_punch' | 'clear_hollowing' | null>(null);
  const [isApplyingHolePunch, setIsApplyingHolePunch] = useState(false);
  const [pendingHolePunchAutoApplyModelId, setPendingHolePunchAutoApplyModelId] = useState<string | null>(null);
  const [selectedHolePunchPlacementIds, setSelectedHolePunchPlacementIds] = useState<string[]>([]);
  const [, setHoveredHolePunchPlacementId] = useState<string | null>(null);
  const [, setHolePunchHoverPlacement] = useState<HolePunchPlacementState | null>(null);
  const [, setShowDamagedModelDialog] = useState(false);
  const hollowingSourceByModelIdRef = useRef(new Map<string, HollowingSourceEntry>());
  const hollowPreviewResultCacheRef = useRef(new Map<string, HollowPreviewCacheEntry>());

  const holePunch = useHolePunchManager({
    scene,
    transformMgr,
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    hollowingState,
    hollowingDraftEnabled,
    hollowPreview: null,
    isShellOpenFaceSelected,
    defaultHolePunchState: DEFAULT_HOLE_PUNCH,
    recommendedHolePunchDepthMm: DEFAULT_HOLE_PUNCH.depthMm,
    setHollowingState,
    setIsShellOpenFaceSelected,
    setHollowingDraftEnabled,
    persistActiveModelModifiers: (next, options) => {
      if (scene.activeModelId) scene.setModelMeshModifiers(scene.activeModelId, next, options);
    },
    setPendingModifierResetAction,
    hollowingSourceByModelIdRef,
    hollowPreviewResultCacheRef,
    isApplyingHolePunch,
    setIsApplyingHolePunch,
    isApplyingHollowing: false,
    pendingHolePunchAutoApplyModelId,
    setPendingHolePunchAutoApplyModelId,
    selectedHolePunchPlacementIds,
    setSelectedHolePunchPlacementIds,
    setHoveredHolePunchPlacementId,
    setHolePunchHoverPlacement,
    showOperationError: (message) => { operationErrors.push(message); },
    setShowDamagedModelDialog,
    beginFinalizing: () => {},
    clearFinalizing: () => {},
    nextPaint: () => Promise.resolve(),
  });

  useEffect(() => {
    onRender({ scene, holePunch });
  });
  return null;
}

async function waitFor(condition: () => boolean, label: string, timeoutMs = 10_000) {
  const start = Date.now();
  while (!condition()) {
    if (Date.now() - start > timeoutMs) assert.fail(`timed out waiting for ${label}`);
    await settle(20);
  }
}

function hitOn(modelId: string, point: THREE.Vector3): THREE.Intersection {
  const object = new THREE.Mesh();
  object.userData.modelId = modelId;
  return {
    distance: 1,
    point,
    object,
    face: { a: 0, b: 1, c: 2, normal: new THREE.Vector3(0, 0, 1), materialIndex: 0 },
  };
}

test('hole punch edits land in undo history', async (t) => {
  let mounted: Mounted | null = null;
  const tree = await renderWithProviders(<Probe onRender={(next) => { mounted = next; }} />);
  const current = () => {
    assert.ok(mounted, 'hooks mounted');
    return mounted;
  };
  try {
    await current().scene.loadFiles([new File([CUBE_STL], 'cube.stl', { type: 'model/stl' })]);
    await waitFor(() => current().scene.models.length === 1, 'the cube to load');
    const modelId = current().scene.models[0].id;
    current().scene.setActiveModelId(modelId);
    await settle(50);
    const holes = () => current().scene.getModelMeshModifiers(modelId)?.holePunches ?? [];

    await t.test('adding a hole is one step', async () => {
      clearHistory();
      current().holePunch.handleHolePunchClick(hitOn(modelId, new THREE.Vector3(5, 5, 10)));
      await settle(20);
      assert.equal(holes().length, 1);
      assert.equal(getUndoCount(), 1);
      undo();
      await settle(20);
      assert.equal(holes().length, 0, 'undo removes the hole');
      redo();
      await settle(20);
      assert.equal(holes().length, 1, 'redo puts it back');
    });

    await t.test('a run of radius edits is one step', async () => {
      clearHistory();
      const placementId = holes()[0].id;
      current().holePunch.handleSelectHolePunchPlacement(placementId);
      await settle(20);
      for (const radiusMm of [2.5, 3, 3.5]) {
        current().holePunch.handleHolePunchStateChange({ ...DEFAULT_HOLE_PUNCH, radiusMm });
        await settle(20);
      }
      assert.equal(holes()[0].radiusMm, 3.5);
      assert.equal(getUndoCount(), 1);
      undo();
      await settle(20);
      assert.equal(holes()[0].radiusMm, 2, 'undo returns to the radius before the run');
    });

    await t.test('two holes added in a row are two steps', async () => {
      // With a hole selected, a click on the model only clears the selection.
      current().holePunch.handleHolePunchClick(hitOn(modelId, new THREE.Vector3(5, 5, 10)));
      await settle(20);
      clearHistory();
      current().holePunch.handleHolePunchClick(hitOn(modelId, new THREE.Vector3(2, 2, 10)));
      await settle(20);
      current().holePunch.handleHolePunchClick(hitOn(modelId, new THREE.Vector3(8, 8, 10)));
      await settle(20);
      assert.equal(holes().length, 3);
      assert.equal(getUndoCount(), 2);
    });

    await t.test('applying the holes is one step that restores geometry and drafts together', async () => {
      const punched = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0, 1, 0]);
      const tauriWindow = window as unknown as { __TAURI_INTERNALS__?: unknown };
      tauriWindow.__TAURI_INTERNALS__ ??= {};
      mockIPC((cmd) => {
        if (cmd === 'mesh_store_put') return 'punch-source';
        if (cmd === 'mesh_punch_staged') {
          return JSON.stringify({ sourceTriangleCount: 12, outputTriangleCount: 2, removedTriangleCount: 10, punchCount: 3, meshId: 'punched' });
        }
        if (cmd === 'mesh_store_read') return new Uint8Array(punched.buffer);
        return null;
      });
      try {
        clearHistory();
        const geometryBefore = current().scene.models[0].geometry.geometry;
        current().holePunch.handleApplyHolePunch();
        await waitFor(() => current().scene.models[0].geometry.geometry !== geometryBefore, 'the punched geometry');
        await settle(20);
        assert.equal(current().scene.getModelMeshModifiers(modelId)?.holePunchesBakedIntoGeometry, true);
        assert.equal(getUndoCount(), 1);

        undo();
        await settle(20);
        assert.equal(current().scene.models[0].geometry.geometry, geometryBefore, 'undo restores the geometry');
        assert.equal(current().scene.getModelMeshModifiers(modelId)?.holePunchesBakedIntoGeometry, false);
        assert.equal(holes().length, 3, 'the holes are drafts again');
      } finally {
        clearMocks();
        delete tauriWindow.__TAURI_INTERNALS__;
      }
    });
    assert.deepEqual(operationErrors, [], 'no error toast');
  } finally {
    await tree.unmount();
  }
});

// Hollowed with the holes already in: the hole-punch source is the solid from before punching.
// Changing the holes punched that solid again (or restored it), so the hollowing was lost silently.
const PUNCHED_SOLID = 101;
const HOLLOWED = 202;
const REHOLLOWED = 303;
const PUNCHED_SHELL = 404;
// Each mesh the backend sees is told apart by its first x coordinate.
const tagged = (tag: number) => new Float32Array([tag, 0, 0, 1, 0, 0, 0, 1, 0]);

/** Punches the cube, then hollows it the way handleApplyHollowing does with holes baked. */
async function punchThenHollow(options: { hollowFails?: boolean } = {}) {
  let mounted: Mounted | null = null;
  const tree = await renderWithProviders(<Probe onRender={(next) => { mounted = next; }} />);
  const current = () => {
    assert.ok(mounted, 'hooks mounted');
    return mounted;
  };
  const tauriWindow = window as unknown as { __TAURI_INTERNALS__?: unknown };
  tauriWindow.__TAURI_INTERNALS__ ??= {};
  const stored = new Map<string, number>();
  const hollowCalls: Array<Record<string, unknown>> = [];
  let puts = 0;
  let punchCalls = 0;
  mockIPC((cmd, args) => {
    if (cmd === 'mesh_store_put') {
      const bytes = args as Uint8Array;
      puts += 1;
      stored.set(`mesh-${puts}`, new Float32Array(bytes.buffer, bytes.byteOffset, 1)[0]);
      return `mesh-${puts}`;
    }
    if (cmd === 'mesh_hollow_staged') {
      hollowCalls.push(JSON.parse((args as { optionsJson: string }).optionsJson));
      if (options.hollowFails) return JSON.stringify({ removedVoxels: 0, outputTriangleCount: 0 });
      stored.set('rehollowed', REHOLLOWED);
      return JSON.stringify({ removedVoxels: 50, outputTriangleCount: 1, meshId: 'rehollowed' });
    }
    if (cmd === 'mesh_punch_staged') {
      punchCalls += 1;
      const source = stored.get((args as { meshId: string }).meshId);
      stored.set(`punched-${punchCalls}`, source === REHOLLOWED ? PUNCHED_SHELL : PUNCHED_SOLID);
      return JSON.stringify({ sourceTriangleCount: 12, outputTriangleCount: 1, removedTriangleCount: 11, punchCount: 1, meshId: `punched-${punchCalls}` });
    }
    if (cmd === 'mesh_store_read') {
      return new Uint8Array(tagged(stored.get((args as { meshId: string }).meshId) ?? -1).buffer);
    }
    return null;
  });
  const firstX = () => (current().scene.models[0].geometry.geometry.getAttribute('position').array as Float32Array)[0];
  operationErrors.length = 0;
  await current().scene.loadFiles([new File([CUBE_STL], 'cube.stl', { type: 'model/stl' })]);
  await waitFor(() => current().scene.models.length === 1, 'the cube to load');
  const modelId = current().scene.models[0].id;
  current().scene.setActiveModelId(modelId);
  await settle(50);
  const modifiers = () => current().scene.getModelMeshModifiers(modelId);

  current().holePunch.handleHolePunchClick(hitOn(modelId, new THREE.Vector3(5, 5, 10)));
  await settle(20);
  current().holePunch.handleApplyHolePunch();
  await waitFor(() => firstX() === PUNCHED_SOLID, 'the punched solid');
  await settle(20);
  assert.equal(modifiers()?.holePunchesBakedIntoGeometry, true);
  const solidBeforePunch = modifiers()?.holePunchSourcePositionsBase64;
  assert.ok(solidBeforePunch, 'the solid from before punching is kept');

  const punchedSolidSnapshot = snapshotGeometryPositions(current().scene.models[0].geometry.geometry);
  const hollowedGeometry = new THREE.BufferGeometry();
  hollowedGeometry.setAttribute('position', new THREE.BufferAttribute(tagged(HOLLOWED), 3));
  current().scene.replaceModelGeometry(modelId, hollowedGeometry, { id: 'test.hollow', message: 'Hollow' }, {
    meshModifiersAfter: {
      ...(modifiers() ?? {}),
      hollowing: {
        enabled: true,
        bakedIntoGeometry: true,
        sourcePositionsBase64: punchedSolidSnapshot.sourcePositionsBase64,
        sourcePositionCount: punchedSolidSnapshot.sourcePositionCount,
        mode: 'cavity',
        voxelSizeMm: 0.65,
        shellThicknessMm: 2.4,
        openFace: 'z_max',
      },
      holePunchesBakedOverHollowing: false,
    },
  });
  await waitFor(() => firstX() === HOLLOWED, 'the hollowed geometry');
  await settle(20);
  const placementId = current().holePunch.activeHolePunchPlacements[0].id;
  const cleanup = async () => {
    clearMocks();
    delete tauriWindow.__TAURI_INTERNALS__;
    await tree.unmount();
  };
  return { current, modelId, modifiers, firstX, placementId, solidBeforePunch, hollowCalls, cleanup };
}

test('moving a hole punched before hollowing keeps the hollowing', async () => {
  const t = await punchThenHollow();
  try {
    const { current, placementId } = t;
    current().holePunch.handleHolePunchGizmoMoveStart(placementId);
    current().holePunch.handleHolePunchGizmoMove(placementId, new THREE.Vector3(2, 0, 0));
    current().holePunch.handleHolePunchGizmoMoveEnd(placementId);
    await settle(20);
    clearHistory();
    current().holePunch.handleApplyHolePunch();
    await waitFor(() => t.firstX() !== HOLLOWED || operationErrors.length > 0, 'the apply to finish');
    await settle(20);

    assert.deepEqual(operationErrors, [], 'no error');
    assert.notEqual(t.firstX(), PUNCHED_SOLID, 'the hollowing is not lost: the solid was not punched again');
    assert.equal(t.firstX(), PUNCHED_SHELL, 'the re-hollowed body was punched');
    assert.equal(t.hollowCalls.length, 1, 'hollowed again once');
    assert.equal(t.hollowCalls[0].mode, 'cavity');
    assert.equal(t.hollowCalls[0].shellThicknessMm, 2.4, 'with the same settings');
    const after = t.modifiers();
    assert.equal(after?.hollowing?.enabled, true, 'the hollowing stays');
    assert.equal(after?.hollowing?.sourcePositionsBase64, t.solidBeforePunch, 'its source is now the solid without holes');
    assert.equal(after?.holePunchesBakedOverHollowing, true, 'the holes now sit in the hollowed body');
    assert.equal(after?.holePunchesBakedIntoGeometry, true);
    assert.deepEqual(after?.holePunchAppliedPlacements?.map((p) => p.id), [placementId], 'only the moved hole, once');
    assert.equal(getUndoCount(), 1, 'one undo step');
    undo();
    await settle(20);
    assert.equal(t.firstX(), HOLLOWED, 'undo returns to the hollowed body with the old hole');
    assert.equal(t.modifiers()?.holePunchesBakedOverHollowing, false);
  } finally {
    await t.cleanup();
  }
});

test('deleting the last hole punched before hollowing keeps the hollowing', async () => {
  const t = await punchThenHollow();
  try {
    t.current().holePunch.handleSelectHolePunchPlacement(t.placementId);
    await settle(20);
    t.current().holePunch.handleDeleteSelectedHolePunchPlacement();
    await waitFor(() => t.firstX() !== HOLLOWED || operationErrors.length > 0, 'the delete to finish');
    await settle(20);
    assert.deepEqual(operationErrors, [], 'no error');
    assert.equal(t.firstX(), REHOLLOWED, 'the solid without holes, hollowed again, not the bare solid');
    const after = t.modifiers();
    assert.equal(after?.hollowing?.enabled, true);
    assert.equal(after?.hollowing?.sourcePositionsBase64, t.solidBeforePunch);
    assert.equal(after?.holePunchesBakedIntoGeometry, false);
    assert.deepEqual(after?.holePunches, []);
    assert.equal(after?.holePunchSourcePositionsBase64, undefined);
  } finally {
    await t.cleanup();
  }
});

test('when hollowing again fails, the holes are not changed and a message says why', async () => {
  const t = await punchThenHollow({ hollowFails: true });
  try {
    const { current, placementId } = t;
    current().holePunch.handleHolePunchGizmoMoveStart(placementId);
    current().holePunch.handleHolePunchGizmoMove(placementId, new THREE.Vector3(2, 0, 0));
    current().holePunch.handleHolePunchGizmoMoveEnd(placementId);
    await settle(20);
    current().holePunch.handleApplyHolePunch();
    await waitFor(() => operationErrors.length > 0, 'the message');
    await settle(20);
    assert.match(operationErrors[0], /hollowing would be lost/);
    assert.equal(t.firstX(), HOLLOWED, 'the hollowed body is unchanged');
    assert.equal(t.modifiers()?.hollowing?.enabled, true);
  } finally {
    await t.cleanup();
  }
});
