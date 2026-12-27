// User-adjustable UI scale, applied via native webview zoom (Webview::setZoom).
// The base UI is a fixed reference density; this lets users magnify or compact
// the whole interface. Default 1 (100%) = the DPI-correct reference size.

// The scale is any factor within [MIN_UI_SCALE, MAX_UI_SCALE]; UI_SCALE_PRESETS
// are the quick-picks offered in the settings dropdown, and a "Custom" option
// lets users type any value in that range.
export type UiScaleValue = number;

export const UI_SCALE_STORAGE_KEY = 'ui-scale';
const UI_SCALE_EVENT = 'ui-scale-changed';

export const DEFAULT_UI_SCALE: UiScaleValue = 1;

export const MIN_UI_SCALE: UiScaleValue = 0.8;
export const MAX_UI_SCALE: UiScaleValue = 2;

export const UI_SCALE_PRESETS: readonly UiScaleValue[] = [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];

/** Keyboard zoom step (Ctrl +/−), in percent. */
export const UI_SCALE_STEP_PERCENT = 10;

export function normalizeUiScale(input: unknown): UiScaleValue {
  if (typeof input === 'number' && Number.isFinite(input)) {
    return Math.max(MIN_UI_SCALE, Math.min(MAX_UI_SCALE, input));
  }
  return DEFAULT_UI_SCALE;
}

/**
 * One keyboard step from `scale` on the 10 % grid: 125 % → 130 % up, 120 % down;
 * a value already on the grid moves by a full step. Clamped to the range.
 */
export function stepUiScale(scale: UiScaleValue, direction: 1 | -1): UiScaleValue {
  // Rounding to whole percent first keeps float noise (1.1 * 100 = 110.00000000000001)
  // from being read as "just above the grid line".
  const percent = Math.round(normalizeUiScale(scale) * 100);
  const step = UI_SCALE_STEP_PERCENT;
  const nextPercent = direction > 0
    ? Math.floor(percent / step) * step + step
    : Math.ceil(percent / step) * step - step;
  return normalizeUiScale(nextPercent / 100);
}

/**
 * Keyboard step that works from what the user sees. `limit` is the largest
 * scale the current window allows (null = no limit known). Stepping up at the
 * limit leaves the saved wish alone instead of silently raising it; stepping
 * down starts from the visible value so the first press already shrinks the UI.
 */
export function stepUiScaleFromVisible(
  saved: UiScaleValue,
  limit: UiScaleValue | null,
  direction: 1 | -1,
): UiScaleValue {
  const wish = normalizeUiScale(saved);
  const cap = limit == null ? MAX_UI_SCALE : Math.min(MAX_UI_SCALE, Math.max(MIN_UI_SCALE, limit));
  const visible = Math.min(wish, cap);
  if (direction > 0 && visible >= cap - 0.0005) return wish;
  return stepUiScale(visible, direction);
}

export function resetUiScale(): void {
  saveUiScale(DEFAULT_UI_SCALE);
}

// ── Window limit ──────────────────────────────────────────────────────────
// useUiScale publishes the largest scale the current window allows, so the
// keyboard steps and the settings tab can work from the visible value.
const UI_SCALE_LIMIT_EVENT = 'ui-scale-limit-changed';
let currentUiScaleLimit: UiScaleValue | null = null;

export function getUiScaleLimit(): UiScaleValue | null {
  return currentUiScaleLimit;
}

export function setUiScaleLimit(limit: UiScaleValue | null): void {
  const next = limit == null || !Number.isFinite(limit) ? null : limit;
  if (next === currentUiScaleLimit) return;
  currentUiScaleLimit = next;
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(UI_SCALE_LIMIT_EVENT, { detail: next }));
  }
}

export function subscribeToUiScaleLimit(listener: () => void): () => void {
  if (typeof window === 'undefined') return () => {};
  window.addEventListener(UI_SCALE_LIMIT_EVENT, listener);
  return () => window.removeEventListener(UI_SCALE_LIMIT_EVENT, listener);
}

/** Ctrl + / Ctrl − / Ctrl 0 as dispatched by the hotkey manager. */
export function applyUiScaleShortcut(action: 'in' | 'out' | 'reset'): void {
  if (action === 'reset') {
    resetUiScale();
    return;
  }
  const saved = getSavedUiScale();
  const next = stepUiScaleFromVisible(saved, getUiScaleLimit(), action === 'in' ? 1 : -1);
  if (Math.abs(next - saved) < 0.0005) return;
  saveUiScale(next);
}

export function getSavedUiScale(): UiScaleValue {
  if (typeof window === 'undefined') return DEFAULT_UI_SCALE;

  try {
    const raw = window.localStorage.getItem(UI_SCALE_STORAGE_KEY);
    if (raw == null) return DEFAULT_UI_SCALE;
    return normalizeUiScale(JSON.parse(raw));
  } catch {
    return DEFAULT_UI_SCALE;
  }
}

export function saveUiScale(scale: UiScaleValue): void {
  if (typeof window === 'undefined') return;

  const normalized = normalizeUiScale(scale);

  try {
    window.localStorage.setItem(UI_SCALE_STORAGE_KEY, JSON.stringify(normalized));
  } catch {
    // ignore storage failures
  }

  window.dispatchEvent(new CustomEvent(UI_SCALE_EVENT, { detail: normalized }));
}

export function subscribeToUiScale(listener: () => void): () => void {
  if (typeof window === 'undefined') return () => {};

  const onStorage = (event: StorageEvent) => {
    if (event.key && event.key !== UI_SCALE_STORAGE_KEY) return;
    listener();
  };

  const onCustom = () => listener();

  window.addEventListener('storage', onStorage);
  window.addEventListener(UI_SCALE_EVENT, onCustom as EventListener);

  return () => {
    window.removeEventListener('storage', onStorage);
    window.removeEventListener(UI_SCALE_EVENT, onCustom as EventListener);
  };
}
