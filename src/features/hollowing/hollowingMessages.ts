/**
 * Error toasts for hollowing and hole punching. Module level for the same React Compiler
 * reason as `sceneImportMessages.ts`.
 */

import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import type { LocaleFormat } from '@/utils/localeNumber';

type Translate = (descriptor: MessageDescriptor) => string;

export function hollowingDesktopOnlyMessage(translate: Translate): string {
  return translate(msg`Hollowing is available in RayCraft Desktop only.`);
}

export function hollowingPreviewDesktopOnlyMessage(translate: Translate): string {
  return translate(msg`Hollowing preview is available in RayCraft Desktop only.`);
}

export function hollowingFailedMessage(message: string, translate: Translate): string {
  return translate(msg`Hollowing failed: ${message}`);
}

export function hollowingPreviewFailedMessage(message: string, translate: Translate): string {
  return translate(msg`Hollowing preview failed: ${message}`);
}

export function shellModeNeedsFaceMessage(translate: Translate): string {
  return translate(msg`Pick the face to open before applying Shell mode.`);
}

export function hollowingRemoveUnavailableMessage(translate: Translate): string {
  return translate(msg`Cannot remove hollowing: original geometry is unavailable.`);
}

export function holePunchDesktopOnlyMessage(translate: Translate): string {
  return translate(msg`Hole punching is available in RayCraft Desktop only.`);
}

export function holePunchSourceMissingMessage(translate: Translate): string {
  return translate(msg`Hole punch source snapshot is missing or invalid. Re-apply cannot continue.`);
}

export function holePunchFailedMessage(message: string, translate: Translate): string {
  return translate(msg`Hole punching failed: ${message}`);
}

/**
 * What the user needs to know after an open-face shell was applied, or null when the opening
 * went through the cavity ceiling as planned. Depths come in model millimetres; the caller
 * converts them to the scene scale. `fmt` writes them with the locale's decimal separator.
 */
export function openFaceOutcomeMessage(
  report: { status: string; cavityDepthMm: number; reachMm: number; cutDepthMm: number } | undefined,
  translate: Translate,
  fmt: Pick<LocaleFormat, 'fixed'>,
): string | null {
  if (!report || report.status === 'opened_through_ceiling') return null;
  if (report.status === 'opened_flat_cut') {
    const cutMm = fmt.fixed(report.cutDepthMm, 1);
    return translate(msg`The opening was cut flat: the model is ${cutMm} mm shorter on the open face. An opening through the cavity ceiling alone would have left the rim thinner than the shell.`);
  }
  if (report.status === 'no_cavity_at_face') {
    const depthMm = fmt.fixed(report.cavityDepthMm, 1);
    const reachMm = fmt.fixed(report.reachMm, 1);
    return translate(msg`No opening was cut: the cavity starts ${depthMm} mm below the chosen face, deeper than an opening may reach (${reachMm} mm). The model was hollowed closed. Choose another face or punch drain holes.`);
  }
  return translate(msg`The opening could not be cut. The model was hollowed closed. Choose another face or punch drain holes.`);
}

/**
 * Holes punched before hollowing could not be changed: their source is the solid from before
 * punching, and hollowing it again failed. Nothing was changed rather than losing the hollowing.
 */
export function holePunchRehollowFailedMessage(reason: string, translate: Translate): string {
  return translate(msg`The holes were not changed: the model could not be hollowed again before punching (${reason}). Without that, the hollowing would be lost. Remove the hollowing, change the holes, then apply the hollowing again.`);
}

export function holePunchOpenShellMessage(translate: Translate): string {
  return translate(msg`The holes could not be punched into this open shell. Apply the hollowing again, then punch the holes.`);
}

/**
 * What the user needs to know after a hollowing with hive was computed, or null when the hive
 * was built. The hive is never combined with an open face: then the result has none.
 */
export function hiveOutcomeMessage(
  report: { status: string; filledShare?: number } | undefined,
  translate: Translate,
): string | null {
  if (!report || report.status === 'applied') return null;
  if (report.status === 'filled_too_much') {
    const share = report.filledShare;
    const percent = String(Math.round(Math.max(0, typeof share === 'number' && Number.isFinite(share) ? share : 0) * 100));
    return translate(msg`Computed without hive: the holes reach too few hive cells, so ${percent} % of the cavity would have been filled with resin. Move the holes or add more.`);
  }
  if (report.status === 'punch_refused') {
    return translate(msg`The holes could not be punched into the hive body. Nothing was changed.`);
  }
  if (report.status === 'blocked_open_face') {
    return translate(msg`Computed without hive: Hive is not available with an open face.`);
  }
  if (report.status === 'blocked_mode') {
    return translate(msg`Computed without hive: Hive is only available in the Cavity mode.`);
  }
  if (report.status === 'not_needed') {
    return translate(msg`No hive needed: no unsupported ceiling is wider than one hive cell.`);
  }
  return translate(msg`Computed without hive: the hive lattice could not be built.`);
}

/** The hive was left out (or a hive model was not changed) because the model is scaled unevenly. */
export function hiveUnevenScaleMessage(translate: Translate): string {
  return translate(msg`Hive needs an evenly scaled model: with uneven scaling its walls would be thinner than set. Scale the model evenly, then apply again.`);
}