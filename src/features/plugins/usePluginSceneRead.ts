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
  /** For the scope of an action (actions contract v2). */
  selectedModelIds?: readonly string[];
  activePlateId?: string;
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
    pluginAnalysisStore.noteScene({
      hasModels: source.models.length > 0,
      selectedModelIds: [...(source.selectedModelIds ?? [])],
      activePlateId: source.activePlateId ?? null,
    });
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

/** A plugin that reads the scene is installed, or a job of one is still running. */
export function isPluginAnalysisAvailable(state: PluginAnalysisState): boolean {
  return state.plugins.length > 0 || state.job !== null;
}

/**
 * AI Analysis is open but no plugin offers it any more (removed, or the list
 * came back empty). Not before the first list: a restored mode must not be dropped early.
 */
export function shouldLeaveAnalysisMode(mode: string, loaded: boolean, available: boolean): boolean {
  return mode === 'analysis' && loaded && !available;
}

const hasAnalysisPlugins = () => isPluginAnalysisAvailable(pluginAnalysisStore.getState());
const analysisPluginsLoaded = () => pluginAnalysisStore.getState().pluginsLoaded;
const serverSnapshotFalse = () => false;

/** Whether the AI Analysis step and its panels are offered. */
export function usePluginAnalysisAvailable(): boolean {
  return React.useSyncExternalStore(pluginAnalysisStore.subscribe, hasAnalysisPlugins, serverSnapshotFalse);
}

/** The installed plugins have been listed at least once (false in the browser build). */
export function usePluginAnalysisLoaded(): boolean {
  return React.useSyncExternalStore(pluginAnalysisStore.subscribe, analysisPluginsLoaded, serverSnapshotFalse);
}
