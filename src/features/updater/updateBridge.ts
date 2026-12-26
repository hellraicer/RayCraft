/**
 * Bridge to the RayCraft updater commands in Rust (`updater_channel.rs`).
 *
 * Rules (RayCraft):
 *  - a check only reads the small feed file; nothing is downloaded;
 *  - download + install run only after the user confirmed in a dialog;
 *  - the automatic check can be switched off (`setAutoCheckEnabled`);
 *  - portable copies may show a hint, but never install.
 *
 * Browser-mode calls return null gracefully.
 */

import { Channel, invoke } from '@tauri-apps/api/core';
import { relaunch } from '@tauri-apps/plugin-process';
import { detectPlatform } from '@/hooks/usePlatform';

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export type UpdateInfo = {
  version: string;
  currentVersion: string;
  body: string | undefined;
  date: string | undefined;
  /** False for portable copies: show the release page instead of "Install". */
  installSupported: boolean;
  releaseUrl: string;
  /** Identity of exactly this update; installing a different one is refused. */
  confirmToken: string;
};

export type DownloadProgress = {
  contentLength: number;
  downloaded: number;
};

export type UpdateChannel = 'stable' | 'dev';

export type UpdaterStatus = {
  installSupported: boolean;
  portable: boolean;
  releasesUrl: string;
  testFeed: boolean;
};

/** Error classes sent by Rust as `"<kind>: <detail>"`. */
export type UpdateErrorKind =
  | 'feed-unreachable'
  | 'feed-invalid'
  | 'no-platform'
  | 'insecure-url'
  | 'signature-invalid'
  | 'download-failed'
  | 'install-not-supported'
  | 'no-cached-update'
  | 'update-changed'
  | 'other';

const ERROR_KINDS: readonly UpdateErrorKind[] = [
  'feed-unreachable',
  'feed-invalid',
  'no-platform',
  'insecure-url',
  'signature-invalid',
  'download-failed',
  'install-not-supported',
  'no-cached-update',
  'update-changed',
  'other',
];

export class UpdateError extends Error {
  readonly kind: UpdateErrorKind;
  readonly detail: string;
  constructor(kind: UpdateErrorKind, detail: string) {
    super(`${kind}: ${detail}`);
    this.name = 'UpdateError';
    this.kind = kind;
    this.detail = detail;
  }
}

/** Parse a backend error string; unknown shapes become `other`. */
export function parseUpdaterError(raw: unknown): UpdateError {
  if (raw instanceof UpdateError) return raw;
  const text = raw instanceof Error ? raw.message : String(raw ?? '');
  const match = /^([a-z-]+):\s?([\s\S]*)$/.exec(text);
  if (match && (ERROR_KINDS as readonly string[]).includes(match[1])) {
    return new UpdateError(match[1] as UpdateErrorKind, match[2]);
  }
  return new UpdateError('other', text);
}

// ---------------------------------------------------------------------------
// Addresses (RayCraft only)
// ---------------------------------------------------------------------------

export const RAYCRAFT_RELEASES_URL = 'https://github.com/hellraicer/RayCraft/releases';

export function releaseTagUrl(version: string): string {
  return `${RAYCRAFT_RELEASES_URL}/tag/v${version}`;
}

// ---------------------------------------------------------------------------
// Tauri availability check (gets rid of errors in pure frontend mode)
// ---------------------------------------------------------------------------

function isTauriAvailable(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/** True when updates are installed outside the app (Linux builds). */
export function updatesAreExternal(): boolean {
  return detectPlatform() === 'linux';
}

export async function getUpdaterStatus(): Promise<UpdaterStatus | null> {
  if (!isTauriAvailable()) return null;
  try {
    return await invoke<UpdaterStatus>('updater_status_command');
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Automatic check on/off (default on; it only reads the feed)
// ---------------------------------------------------------------------------

export const STORAGE_KEY_AUTO_CHECK = 'raycraft-updater-auto-check';
export const AUTO_CHECK_EVENT = 'raycraft-updater-auto-check-changed';

type MinimalStorage = Pick<Storage, 'getItem' | 'setItem'>;

function defaultStorage(): MinimalStorage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null;
  } catch {
    return null;
  }
}

export function isAutoCheckEnabled(storage: MinimalStorage | null = defaultStorage()): boolean {
  try {
    return storage?.getItem(STORAGE_KEY_AUTO_CHECK) !== '0';
  } catch {
    return true;
  }
}

export function setAutoCheckEnabled(enabled: boolean, storage: MinimalStorage | null = defaultStorage()): void {
  try {
    storage?.setItem(STORAGE_KEY_AUTO_CHECK, enabled ? '1' : '0');
  } catch {
    // ignore storage errors
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(AUTO_CHECK_EVENT, { detail: enabled }));
  }
}

// ---------------------------------------------------------------------------
// Unsaved work
// ---------------------------------------------------------------------------

type SceneHooks = {
  __df_hasUnsavedSceneChanges?: () => boolean;
  /** Resolves false (or void from older builds) when nothing was written. */
  __df_flushAutosave?: () => Promise<boolean | void>;
};

/**
 * True when the open scene has changes that are not saved to its file. An
 * unknown state (no hook, hook throws, hook returns something else) counts as
 * unsaved: better one question too many.
 */
export function hasUnsavedSceneChanges(win: unknown = typeof window !== 'undefined' ? window : undefined): boolean {
  try {
    const hook = (win as SceneHooks | undefined)?.__df_hasUnsavedSceneChanges;
    if (typeof hook !== 'function') return true;
    return hook() !== false;
  } catch {
    return true;
  }
}

/**
 * Write the recovery autosave before the installer closes the app. Returns
 * false when it failed or no autosave hook exists, so the UI can say so and
 * ask again instead of closing the app silently.
 */
export async function flushSceneAutosave(win: unknown = typeof window !== 'undefined' ? window : undefined): Promise<boolean> {
  try {
    const flush = (win as SceneHooks | undefined)?.__df_flushAutosave;
    if (typeof flush !== 'function') return false;
    return (await flush()) === true;
  } catch (err) {
    console.warn('[updater] autosave before update failed:', err);
    return false;
  }
}

/**
 * Whether the MCP server / HTTP API of this installation (or one of its jobs) is running,
 * so the update card can say so before the installer asks. False when unknown.
 */
export async function isHeadlessRunning(): Promise<boolean> {
  if (!isTauriAvailable()) return false;
  try {
    return (await invoke<boolean>('headless_running_command')) === true;
  } catch {
    return false;
  }
}

/** What the update card knows right before the installer starts. */
export interface PreInstallCheck {
  headlessRunning: boolean;
  flushed: boolean;
  unsavedBefore: boolean;
  unsavedAfter: boolean;
}

export interface PreInstallDeps {
  headlessRunning: () => Promise<boolean>;
  hasUnsaved: () => boolean;
  flush: () => Promise<boolean>;
}

/**
 * The checks before the installer, in a fixed order: the headless probe (an IPC round
 * trip) runs first, so nothing is awaited between the last look at unsaved changes and
 * the start of the installer. Probed after the flush, a change made while the probe ran
 * was neither in the autosave nor noticed.
 */
export async function runPreInstallChecks(
  deps: PreInstallDeps = {
    headlessRunning: isHeadlessRunning,
    hasUnsaved: () => hasUnsavedSceneChanges(),
    flush: () => flushSceneAutosave(),
  },
): Promise<PreInstallCheck> {
  const headlessRunning = await deps.headlessRunning();
  const unsavedBefore = deps.hasUnsaved();
  const flushed = await deps.flush();
  // A change made while the autosave ran is not in it: look again afterwards.
  const unsavedAfter = deps.hasUnsaved();
  return { headlessRunning, flushed, unsavedBefore, unsavedAfter };
}

// ---------------------------------------------------------------------------
// Channel preference (kept for compatibility; one feed serves both)
// ---------------------------------------------------------------------------

export async function getUpdateChannel(): Promise<UpdateChannel> {
  if (!isTauriAvailable()) return 'stable';
  try {
    return await invoke<UpdateChannel>('get_saved_update_channel');
  } catch {
    return 'stable';
  }
}

export async function setUpdateChannel(channel: UpdateChannel): Promise<void> {
  if (!isTauriAvailable()) return;
  try {
    await invoke('save_update_channel', { channel });
  } catch {
    // ignore
  }
}

// ---------------------------------------------------------------------------
// Check (reads the feed only)
// ---------------------------------------------------------------------------

type RawCheckResult = {
  updateAvailable: boolean;
  version: string;
  currentVersion: string;
  body: string | null;
  date: string | null;
  installSupported: boolean;
  releaseUrl: string;
  confirmToken: string;
} | null;

/**
 * Returns the newer version, or null when the installed one is current.
 * Throws `UpdateError` when the feed is unreachable or broken, so the UI can
 * say so instead of claiming "up to date".
 */
export async function fetchUpdateInfo(
  channel?: UpdateChannel,
  allowSameVersion = false,
): Promise<UpdateInfo | null> {
  if (!isTauriAvailable() || updatesAreExternal()) return null;
  let result: RawCheckResult;
  try {
    result = await invoke<RawCheckResult>('check_updates', {
      channel: channel ?? null,
      allow_same_version: allowSameVersion,
      allowSameVersion,
    } as unknown as Record<string, unknown>);
  } catch (err) {
    throw parseUpdaterError(err);
  }
  if (!result?.updateAvailable) return null;
  return {
    version: result.version,
    currentVersion: result.currentVersion,
    body: result.body ?? undefined,
    date: result.date ?? undefined,
    installSupported: result.installSupported,
    releaseUrl: result.releaseUrl || releaseTagUrl(result.version),
    confirmToken: result.confirmToken,
  };
}

// ---------------------------------------------------------------------------
// Download + install (only after explicit confirmation)
// ---------------------------------------------------------------------------

type PerformUpdateProgress = {
  downloadedBytes: number;
  totalBytes: number | null;
  phase: string;
};

/**
 * Download and verify exactly the update the user confirmed (`confirmToken`
 * from the check). Installs nothing. Throws `UpdateError` (`update-changed`
 * when a newer check replaced it: show it and ask again).
 */
export async function downloadUpdate(
  confirmToken: string,
  onProgress?: (progress: DownloadProgress) => void,
): Promise<void> {
  if (!isTauriAvailable()) {
    throw new UpdateError('install-not-supported', 'desktop app only');
  }
  // `perform_update` takes a Channel; without it the call never reaches Rust.
  const onChunk = new Channel<PerformUpdateProgress>();
  onChunk.onmessage = ({ downloadedBytes, totalBytes, phase }) => {
    if (phase !== 'downloading') return;
    onProgress?.({ contentLength: totalBytes ?? 0, downloaded: downloadedBytes });
  };
  try {
    await invoke('perform_update', { onChunk, expectedToken: confirmToken });
  } catch (err) {
    throw parseUpdaterError(err);
  }
}

/** Start the installer of the verified download; RayCraft closes. */
export async function installDownloadedUpdate(confirmToken: string): Promise<void> {
  if (!isTauriAvailable()) {
    throw new UpdateError('install-not-supported', 'desktop app only');
  }
  try {
    await invoke('install_downloaded_update', { expectedToken: confirmToken });
  } catch (err) {
    throw parseUpdaterError(err);
  }
  try {
    await relaunch();
  } catch (err) {
    throw parseUpdaterError(err);
  }
}

/** The user cancelled after the download. */
export async function discardDownloadedUpdate(): Promise<void> {
  if (!isTauriAvailable()) return;
  try {
    await invoke('discard_downloaded_update');
  } catch {
    // nothing to discard
  }
}
