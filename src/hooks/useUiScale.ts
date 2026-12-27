'use client';

import { useEffect } from 'react';
import {
  getSavedUiScale,
  setUiScaleLimit,
  subscribeToUiScale,
} from '@/components/settings/uiScalePreference';
import { computeScreenSizeFactor, computeUiZoom, isCollapsedWindowSize } from './uiZoomMath';

// Dynamic imports live outside components: the React Compiler cannot lower `import()`.
const loadCore = () => import('@tauri-apps/api/core');
const loadWebview = () => import('@tauri-apps/api/webview');
const loadWindow = () => import('@tauri-apps/api/window');

// Settles once the first zoom attempt finished (applied, skipped or failed), so
// the startup reveal can wait for it and the window never shows at the old zoom.
let resolveInitialZoom: () => void = () => {};
const initialZoomSettled = new Promise<void>((resolve) => {
  resolveInitialZoom = resolve;
});

/**
 * Resolves when the first zoom is applied, or after `timeoutMs` at the latest —
 * the caller reveals the window either way, so it can never stay hidden.
 */
export function waitForInitialUiZoom(timeoutMs: number): Promise<void> {
  return Promise.race([
    initialZoomSettled,
    new Promise<void>((resolve) => setTimeout(resolve, timeoutMs)),
  ]);
}

/**
 * Window client size in logical px. `innerSize` is the native client area in
 * physical px and does not change with the webview zoom (unlike
 * `window.innerWidth`), so the resize that `setZoom` itself triggers yields the
 * same size and the cap cannot feed back into itself.
 */
async function readLogicalWindowSize(): Promise<{ width: number; height: number } | null> {
  try {
    const { getCurrentWindow } = await loadWindow();
    const win = getCurrentWindow();
    const [size, scaleFactor] = await Promise.all([win.innerSize(), win.scaleFactor()]);
    if (!(scaleFactor > 0)) return null;
    return { width: size.width / scaleFactor, height: size.height / scaleFactor };
  } catch {
    return null;
  }
}

/**
 * Applies the effective UI zoom as native webview zoom (`Webview::setZoom`):
 *
 *   effective zoom = visible scale × screen-size factor
 *
 * The visible scale is the saved wish, capped by `computeUiZoom` so the layout
 * keeps at least 960 × 540 CSS px (never capped below 100 %). The saved wish is
 * left untouched and applies again once the window is large enough. Native page
 * zoom scales the whole interface uniformly and keeps all pointer math
 * consistent, so the 3D canvas, gizmos, and picking stay correct. No-op outside
 * a Tauri webview (e.g. browser dev).
 */
export function useUiScale() {
  useEffect(() => {
    if (typeof window === 'undefined') return;

    let cancelled = false;
    let lastZoom = 0;
    let sequence = 0;

    const applyScale = async () => {
      if (cancelled) return;
      const run = ++sequence;
      try {
        const { isTauri } = await loadCore();
        if (!isTauri()) return;
        const { getCurrentWebview } = await loadWebview();
        const size = await readLogicalWindowSize();
        // A newer call (resize burst) supersedes this one.
        if (cancelled || run !== sequence) return;
        // Minimized: Windows reports 0×0. Keep zoom and limit; the resize on
        // restore applies again. `finally` still settles the startup signal.
        if (isCollapsedWindowSize(size)) return;

        const result = computeUiZoom({
          userScale: getSavedUiScale(),
          screenFactor: computeScreenSizeFactor(window.screen.availWidth),
          windowWidth: size?.width ?? null,
          windowHeight: size?.height ?? null,
        });
        setUiScaleLimit(result.limit);

        if (Math.abs(result.effectiveZoom - lastZoom) < 0.001) return;
        lastZoom = result.effectiveZoom;

        await getCurrentWebview().setZoom(result.effectiveZoom);
      } catch {
        // Not running inside a Tauri webview, or zoom not permitted — ignore.
      } finally {
        // A superseded run leaves the signal to the run that replaced it.
        if (run === sequence) resolveInitialZoom();
      }
    };

    // Apply on startup...
    void applyScale();

    // ...on UI-scale preference change, and on window resize / monitor move
    // (the screen factor and the window cap may change).
    const unsubscribe = subscribeToUiScale(() => {
      void applyScale();
    });
    window.addEventListener('resize', applyScale);

    return () => {
      cancelled = true;
      unsubscribe();
      window.removeEventListener('resize', applyScale);
    };
  }, []);
}
