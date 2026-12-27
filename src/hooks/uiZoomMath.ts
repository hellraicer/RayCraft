// Pure zoom arithmetic for useUiScale, kept free of Tauri/DOM so it is testable.

import { MAX_UI_SCALE } from '@/components/settings/uiScalePreference';

/** The layout must still fit at this many CSS px; the zoom is capped to keep it. */
export const UI_MIN_LAYOUT_WIDTH = 960;
export const UI_MIN_LAYOUT_HEIGHT = 540;

/**
 * Maps the screen's DPI-normalized (logical) size to a base UI scale factor, so
 * the default density is compact on smaller monitors instead of crowded while
 * staying at the reference size on 1440p-and-larger. `screen.avail*` are in
 * CSS px (logical), so this corresponds to the DPI-scaled rendering.
 */
export function computeScreenSizeFactor(width: number): number {
  if (width >= 2000) return 1; // 1440p & larger → reference size
  if (width >= 1600) return 0.9; // 1080p → 90%
  if (width >= 1200) return 0.82; // small laptops
  return 0.72; // tiny
}

export interface UiZoomInput {
  /** Saved user wish (already normalized). */
  userScale: number;
  screenFactor: number;
  /** Window client size in logical px — independent of the webview zoom. */
  windowWidth: number | null;
  windowHeight: number | null;
}

export interface UiZoomResult {
  /** Value for `Webview::setZoom`. */
  effectiveZoom: number;
  /** Scale the user actually sees (what the settings call "100 %"). */
  visibleScale: number;
  /** Largest scale this window allows; never below 1, at most MAX_UI_SCALE. */
  limit: number;
  /** True when the saved wish is above what the window allows. */
  limited: boolean;
}

/**
 * effective zoom = visible scale × screen factor, where the visible scale is the
 * user's wish capped so the zoom stays ≤ min(width/960, height/540). The cap is
 * never below 100 %: a small window is not shrunk under the beta.6 look.
 */
export function computeUiZoom({ userScale, screenFactor, windowWidth, windowHeight }: UiZoomInput): UiZoomResult {
  const factor = Number.isFinite(screenFactor) && screenFactor > 0 ? screenFactor : 1;
  const hasSize = windowWidth != null && windowHeight != null
    && Number.isFinite(windowWidth) && Number.isFinite(windowHeight)
    && windowWidth > 0 && windowHeight > 0;
  const maxZoom = hasSize
    ? Math.min(windowWidth / UI_MIN_LAYOUT_WIDTH, windowHeight / UI_MIN_LAYOUT_HEIGHT)
    : Infinity;
  // Round down to whole percent so the shown limit never overstates the fit.
  const rawLimit = Math.floor((maxZoom / factor) * 100 + 1e-6) / 100;
  const limit = Math.min(MAX_UI_SCALE, Math.max(1, rawLimit));
  const visibleScale = Math.min(userScale, limit);
  return {
    effectiveZoom: visibleScale * factor,
    visibleScale,
    limit,
    limited: userScale > limit + 0.0005,
  };
}

/**
 * True when the reported window size is a real size of zero: Windows reports
 * `innerSize` 0×0 while a window is minimized. That is no layout to fit, so the
 * caller must keep the zoom and the limit as they are instead of treating it as
 * "size unknown" (which would lift the cap). `null` (read failed) is not this case.
 */
export function isCollapsedWindowSize(size: { width: number; height: number } | null): boolean {
  return size != null && !(size.width > 0 && size.height > 0);
}
