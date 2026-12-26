/**
 * Translated strings for the updater that carry an interpolated value.
 *
 * These live at module level on purpose. React Compiler renames locals inside
 * components and hooks (`pct` -> `pct_0`) before the Lingui macro derives the
 * message id, so an interpolation written inside a component ends up with an id
 * the compiled catalogue does not contain — a permanent miss that falls back to
 * the raw source string and prints `{pct_0}%` in production builds. Module-level
 * helpers are outside React Compiler's reach, so their ids stay stable.
 */

import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';

type Translate = (descriptor: MessageDescriptor) => string;

/** Download progress as a percentage, e.g. "42%" — Spanish spaces it as "42 %". */
export function formatUpdateProgressPct(pct: number, translate: Translate): string {
  return translate(msg`${pct}%`);
}

/** Release date line under the "Update Available!" notification title. */
export function formatUpdateReleaseLine(releaseDate: string, translate: Translate): string {
  return translate(msg`Release ${releaseDate}`);
}

/** Version chip on the update notification, e.g. "Version 0.1.16". */
export function formatUpdateVersionChip(version: string, translate: Translate): string {
  return translate(msg`Version ${version}`);
}

/** Byte counter under the download spinner, e.g. "12.4 MB / 68.1 MB (18%)". */
export function formatUpdateDownloadedBytes(
  downloaded: string,
  total: string,
  pct: string,
  translate: Translate,
): string {
  return translate(msg`${downloaded} / ${total} (${pct}%)`);
}

/** Version line when the release notes are already showing, e.g. "Version 0.1.16 • update ready". */
export function formatUpdateVersionReady(version: string, translate: Translate): string {
  return translate(msg`Version ${version} • update ready`);
}

/** Plain-language text for an updater error class (detail is shown below it). */
export function describeUpdateError(kind: string, translate: Translate): string {
  switch (kind) {
    case 'feed-unreachable':
      return translate(msg`The update server could not be reached. Check your internet connection and try again later.`);
    case 'feed-invalid':
      return translate(msg`The update information is damaged or incomplete. Nothing was downloaded.`);
    case 'no-platform':
      return translate(msg`The newest release has no installer for this system yet.`);
    case 'insecure-url':
      return translate(msg`The update address is not secure (https). Nothing was downloaded.`);
    case 'signature-invalid':
      return translate(msg`The downloaded update failed the signature check and was rejected. Nothing was installed.`);
    case 'download-failed':
      return translate(msg`The download failed. Nothing was installed.`);
    case 'install-not-supported':
      return translate(msg`This copy cannot update itself. Download the new version from the release page.`);
    case 'no-cached-update':
      return translate(msg`Please check for updates again first.`);
    case 'update-changed':
      return translate(msg`A different update is available now. Nothing was installed; please confirm again.`);
    default:
      return translate(msg`The update did not work.`);
  }
}

/** Subtitle of the "Update & Restart?" confirmation dialog. */
export function formatUpdateReadyToInstall(version: string, translate: Translate): string {
  return translate(msg`Version ${version} is ready to install`);
}
