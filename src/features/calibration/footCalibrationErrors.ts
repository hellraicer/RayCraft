/**
 * Why a foot calibration print cannot be sliced. No dependencies, so the job
 * assembly can throw these without pulling in THREE. The slicing panel shows a
 * translated text per code (`sliceFailure.ts`); the message is the English
 * fallback for logs and the headless CLI.
 */
export type FootCalibrationErrorCode =
  | 'foot-calibration-overlap'
  | 'foot-calibration-renamed'
  | 'foot-calibration-tilted'
  | 'foot-calibration-scaled'
  | 'foot-calibration-mode'
  | 'foot-calibration-zone-occupied';

const MESSAGES: Record<FootCalibrationErrorCode, string> = {
  'foot-calibration-overlap':
    'The foot calibration cubes are too close together for their zones: their areas overlap. '
    + 'Rotate the calibration cubes only in 90° steps (0°, 90°, 180°, 270°), do not scale them, '
    + 'and keep other parts at least 2 mm away from them. Then slice again.',
  'foot-calibration-renamed':
    'A foot calibration model was renamed, so its six zone values are lost (they are part of the name '
    + '"RayCraft-Fusskalibrierung_…"). Give it back its original name or add the calibration model again.',
  'foot-calibration-tilted':
    'The foot calibration cubes must stand flat on the plate. Undo the tilt about X or Y '
    + '(only turning about Z is allowed), then slice again.',
  'foot-calibration-scaled':
    'The foot calibration cubes must not be scaled: the test is made for 10 mm cubes. '
    + 'Set the scale back to 100 %, then slice again.',
  'foot-calibration-mode':
    'The scene holds the foot calibration print, but the material leaves the foot compensation to the '
    + 'printer or to nobody. To calibrate, set "Foot compensation by" to Slicer and switch the foot '
    + 'compensation off on the printer, or remove the calibration model.',
  'foot-calibration-zone-occupied':
    'Something other than its calibration cube lies within 2 mm of a foot calibration cube on the first '
    + 'layers (another part, supports or a raft). Move other parts away and print the calibration cubes '
    + 'without supports or raft.',
};

export class FootCalibrationError extends Error {
  readonly code: FootCalibrationErrorCode;

  constructor(code: FootCalibrationErrorCode) {
    super(MESSAGES[code]);
    this.code = code;
    this.name = 'FootCalibrationError';
  }
}

/** The calibration's error code of an error, also after it crossed a boundary that kept only its text. */
export function footCalibrationErrorCode(error: unknown): FootCalibrationErrorCode | null {
  const code = (error as { code?: unknown } | null)?.code;
  if (typeof code === 'string' && code in MESSAGES) return code as FootCalibrationErrorCode;
  // The engine reports an occupied zone as text (Rust error), tagged with the code.
  const text = typeof error === 'string' ? error : (error as { message?: unknown } | null)?.message;
  if (typeof text === 'string' && text.includes('foot-calibration-zone-occupied')) return 'foot-calibration-zone-occupied';
  return null;
}
