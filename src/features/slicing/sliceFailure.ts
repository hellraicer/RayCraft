import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { footCalibrationErrorCode, type FootCalibrationErrorCode } from '@/features/calibration/footCalibrationErrors';

type Translate = (descriptor: MessageDescriptor, values?: Record<string, unknown>) => string;

/** What the modal says for each foot calibration error, with the remedy. */
const FOOT_CALIBRATION_MESSAGES: Record<FootCalibrationErrorCode, MessageDescriptor> = {
  'foot-calibration-overlap': msg`The foot calibration cubes are too close together: their zones overlap. Rotate the calibration cubes only in 90° steps (0°, 90°, 180°, 270°), do not scale them, and keep other parts at least 2 mm away from them. Then slice again.`,
  'foot-calibration-renamed': msg`The foot calibration model was renamed, so its zone values are lost: they are part of the name "RayCraft-Fusskalibrierung_…". Give it back its original name or add the calibration model again from the material editor.`,
  'foot-calibration-tilted': msg`The foot calibration cubes must stand flat on the plate. Undo the tilt about X or Y (only turning about Z is allowed), then slice again.`,
  'foot-calibration-scaled': msg`The foot calibration cubes must not be scaled: the test is made for 10 mm cubes. Set the scale back to 100 %, then slice again.`,
  'foot-calibration-mode': msg`The foot calibration print is on the plate, but the material leaves the foot compensation to the printer or to nobody. To calibrate, set "Foot compensation by" to Slicer and switch the foot compensation off on the printer, or remove the calibration model.`,
  'foot-calibration-zone-occupied': msg`Something other than its calibration cube lies within 2 mm of a foot calibration cube on the first layers (another part, supports or a raft). Move other parts away and print the calibration cubes without supports or raft.`,
};

/** How a slice run that did not succeed ends in the slicing modal. */
export interface SliceRunStop {
  stage: 'cancelled' | 'failed';
  phase: 'Cancelled' | 'Failed';
  /** What the modal shows; null for a cancelled run. */
  message: string | null;
}

/** The error's own text: an Error's message, a rejected string (Tauri), or `{ message }`. */
export function sliceErrorText(error: unknown): string {
  if (typeof error === 'string') return error.trim();
  if (error instanceof Error) return error.message.trim();
  const message = (error as { message?: unknown } | null)?.message;
  return typeof message === 'string' ? message.trim() : '';
}

export function isSliceAbortError(error: unknown): boolean {
  return (error as { name?: unknown } | null)?.name === 'AbortError';
}

/**
 * The message the slicing modal shows for a failed run. Module scope because a
 * `msg` inside a component is renamed by React Compiler in production builds.
 * Known errors get a translated text with the remedy; anything else shows the
 * error's own text, and an error without text a generic one.
 */
export function formatSliceFailureMessage(translate: Translate, error: unknown): string {
  const code = footCalibrationErrorCode(error);
  if (code) return translate(FOOT_CALIBRATION_MESSAGES[code]);
  const text = sliceErrorText(error);
  return text.length > 0 ? text : translate(msg`Unknown slicing error.`);
}

/**
 * Every error ends the run in a closable state: cancelled for an abort, failed
 * with a message for anything else. Never "running".
 */
export function resolveSliceRunStop(translate: Translate, error: unknown): SliceRunStop {
  if (isSliceAbortError(error)) {
    return { stage: 'cancelled', phase: 'Cancelled', message: null };
  }
  return { stage: 'failed', phase: 'Failed', message: formatSliceFailureMessage(translate, error) };
}
