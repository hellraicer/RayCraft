/**
 * Limits and helpers for a material's dimensional compensation: the shrinkage
 * scale (`scaleCompensationPct`) and the bottom tolerance (`bottomToleranceMm`).
 * The slice engine applies both; it enforces the same limits.
 */

/** Largest accepted shrinkage compensation per axis, in percent. */
export const SCALE_COMPENSATION_PCT_LIMIT = 5;
/** Largest accepted bottom tolerance magnitude, in millimetres. */
export const BOTTOM_TOLERANCE_MM_LIMIT = 1;

export type ScaleCompensationPct = { x: number; y: number; z: number };

/** Scale factor of one axis: `0.25` % gives `1.0025` (100.25 % in CHITUBOX). */
export function scaleCompensationFactor(pct: number): number {
  return 1 + pct / 100;
}

/** The profile's bottom tolerance; profiles saved before the field read as 0. */
export function materialBottomToleranceMm(material: { bottomToleranceMm?: number }): number {
  const value = Number(material.bottomToleranceMm ?? 0);
  return Number.isFinite(value) ? value : 0;
}

/** Course of the bottom tolerance over the bottom and transition layers. */
export type BottomToleranceTaper = 'flat' | 'linear';
/** Who corrects the elephant's foot; see `MaterialProfile.footCompensationBy`. */
export type FootCompensationBy = 'slicer' | 'printer' | 'none';

export const BOTTOM_TOLERANCE_TAPERS: readonly BottomToleranceTaper[] = ['flat', 'linear'];
export const FOOT_COMPENSATION_BY: readonly FootCompensationBy[] = ['slicer', 'printer', 'none'];

/** The profile's taper; missing or unknown reads as `flat`. */
export function materialBottomToleranceTaper(material: { bottomToleranceTaper?: unknown }): BottomToleranceTaper {
  return material.bottomToleranceTaper === 'linear' ? 'linear' : 'flat';
}

/** Who corrects the foot; missing or unknown reads as `slicer` (the behaviour before the field). */
export function materialFootCompensationBy(material: { footCompensationBy?: unknown }): FootCompensationBy {
  const value = material.footCompensationBy;
  return value === 'printer' || value === 'none' ? value : 'slicer';
}

/**
 * The bottom tolerance settings a stored profile carries: the value when it is
 * not 0, the taper when not `flat`, the owner when not `slicer`. Defaults stay
 * absent, so a profile saved before these fields keeps its exact shape.
 */
export function pickBottomToleranceMm(source: unknown): {
  bottomToleranceMm?: number;
  bottomToleranceTaper?: BottomToleranceTaper;
  footCompensationBy?: FootCompensationBy;
} {
  const record = (source ?? {}) as { bottomToleranceMm?: unknown; bottomToleranceTaper?: unknown; footCompensationBy?: unknown };
  const value = Number(record.bottomToleranceMm);
  const taper = materialBottomToleranceTaper(record);
  const by = materialFootCompensationBy(record);
  return {
    ...(Number.isFinite(value) && value !== 0 ? { bottomToleranceMm: value } : {}),
    ...(taper !== 'flat' ? { bottomToleranceTaper: taper } : {}),
    ...(by !== 'slicer' ? { footCompensationBy: by } : {}),
  };
}

/**
 * Throws when a compensation value is not finite or outside its limit, so a bad
 * profile fails the slice with a message instead of printing a wrong part.
 */
export function assertDimensionalCompensation(pct: ScaleCompensationPct, bottomToleranceMm: number): void {
  for (const axis of ['x', 'y', 'z'] as const) {
    const value = pct[axis];
    if (!Number.isFinite(value) || Math.abs(value) > SCALE_COMPENSATION_PCT_LIMIT) {
      throw new Error(
        `Scale compensation ${axis.toUpperCase()} = ${value} % is outside ±${SCALE_COMPENSATION_PCT_LIMIT} %.`,
      );
    }
  }
  if (!Number.isFinite(bottomToleranceMm) || Math.abs(bottomToleranceMm) > BOTTOM_TOLERANCE_MM_LIMIT) {
    throw new Error(
      `Bottom tolerance ${bottomToleranceMm} mm is outside ±${BOTTOM_TOLERANCE_MM_LIMIT} mm.`,
    );
  }
}

/**
 * Why the slice engine would refuse a bottom tolerance for this printer, or null
 * when it can apply one. Mirrors the engine: it rejects PNG-layer formats unless
 * the format declares `bottomToleranceSupported` (NanoDLP encodes from the RLE
 * stream), column-block layers (GOO V5) and multi-tank jobs. Shrinkage has no
 * such limit, it scales the mesh before rasterising.
 */
export function bottomToleranceBlockedReason(options: {
  outputFormat?: string | null;
  formatVersion?: string | null;
  usesPngLayers: boolean;
  /** The format's `bottomToleranceSupported` flag; lifts the PNG-layer block only. */
  bottomToleranceSupported?: boolean;
  isMultiTank: boolean;
}): string | null {
  if (options.isMultiTank) return 'multi-tank printers cannot apply it.';
  if (options.usesPngLayers && options.bottomToleranceSupported !== true) return 'this output format stores PNG layers.';
  const format = (options.outputFormat ?? '').trim().toLowerCase().replace(/^\./, '');
  if (format === 'goo' && /^v?5/i.test((options.formatVersion ?? '').trim())) {
    return 'GOO V5 stores column blocks.';
  }
  return null;
}
