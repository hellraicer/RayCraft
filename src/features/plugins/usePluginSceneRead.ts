import React from 'react';

import {
  getActiveMaterialProfile,
  getActivePrinterProfile,
  getProfileStoreSnapshot,
} from '@/features/profiles/profileStore';
import type { LoadedModel } from '@/features/scene/useSceneCollectionManager';
import type { PlateFrame, PlateOriginMode } from '@/features/scene/plates/plateLayout';
import { isTauriRuntime } from '@/utils/tauriRuntime';
import { pluginAnalysisStore, startSceneReadBridge, type PluginAnalysisState } from './pluginAnalysis';
import { buildSceneReadSnapshot, GeometryRevisionCounter } from './sceneReadSnapshot';

/** What the bridge reads from the scene manager on each request. */
export type SceneReadSource = {
  models: readonly LoadedModel[];
  plateFrames: readonly PlateFrame[];
  view3dSettings: { originMode: PlateOriginMode };
  importProgress: { active: boolean };
};

// Per program start, like the host's revisions; survives the page remounting.
const revisions = new GeometryRevisionCounter();

/**
 * Answers the host's scene requests from the live scene and keeps the plugin
 * job store listening. Mount once, where the scene manager lives.
 */
export function usePluginSceneReadBridge(source: SceneReadSource): void {
  const latest = React.useRef(source);
  React.useEffect(() => {
    latest.current = source;
  });
  React.useEffect(() => {
    if (!isTauriRuntime()) return undefined;
    let stop: (() => void) | null = null;
    let stopped = false;
    void startSceneReadBridge(() => {
      const current = latest.current;
      const profiles = getProfileStoreSnapshot();
      return buildSceneReadSnapshot({
        models: current.models,
        plateFrames: current.plateFrames,
        plateOriginMode: current.view3dSettings.originMode,
        printerProfile: getActivePrinterProfile(profiles),
        materialProfile: getActiveMaterialProfile(profiles),
        geometryPending: current.importProgress.active,
        revisions,
      });
    }, undefined, (id) => latest.current.models.find((model) => model.id === id)?.geometry.geometry).then((unlisten) => {
      if (stopped) unlisten();
      else stop = unlisten;
    }).catch((error) => console.warn('[plugin-job] scene bridge not installed', error));
    void pluginAnalysisStore.attach().catch(() => undefined);
    void pluginAnalysisStore.refreshPlugins();
    return () => {
      stopped = true;
      stop?.();
      pluginAnalysisStore.detach();
    };
  }, []);
}

export function usePluginAnalysisState(): PluginAnalysisState {
  return React.useSyncExternalStore(
    pluginAnalysisStore.subscribe,
    pluginAnalysisStore.getState,
    pluginAnalysisStore.getState,
  );
}

const hasAnalysisPlugins = () => pluginAnalysisStore.getState().plugins.length > 0;
const noAnalysisPlugins = () => false;

/** Whether a plugin that reads the scene is installed: the card shows only then. */
export function usePluginAnalysisAvailable(): boolean {
  return React.useSyncExternalStore(pluginAnalysisStore.subscribe, hasAnalysisPlugins, noAnalysisPlugins);
}
