/**
 * Turns the `material` of an exported material bundle (`{ version, material }`)
 * into the fields for `addMaterialProfile`. Pure, so the round trip is testable.
 *
 * Not taken over on purpose: `id` and `printerProfileId` (the importing printer
 * owns the copy), `locked` (an import is a fresh, editable copy) and
 * `compatiblePrinterProfileIds` (ids of printers in the exporting install).
 */
import type { MaterialProfile } from './profileStore';
import { pickBottomToleranceMm } from './dimensionalCompensation';

export type MaterialBundleImportFields = Partial<Omit<MaterialProfile, 'id' | 'printerProfileId'>>;

function trimmedString(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim().length > 0 ? value.trim() : undefined;
}

function finiteOr(value: unknown, fallback: number): number {
  const n = Number(value);
  return value !== null && value !== undefined && value !== '' && Number.isFinite(n) ? n : fallback;
}

/**
 * Throws when the bundle carries no material object. `fallbackName` and
 * `fallbackLocalSettings` are used when the file has none (as before).
 */
export function materialFieldsFromBundle(
  payload: unknown,
  fallbackName: string,
  fallbackLocalSettings: MaterialProfile['localSettingsByOutput'],
): MaterialBundleImportFields {
  const source = (payload as { material?: unknown } | null | undefined)?.material;
  if (!source || typeof source !== 'object' || Array.isArray(source)) {
    throw new Error('[materialBundleImport] Invalid material bundle payload');
  }
  const s = source as Record<string, any>;
  const color = trimmedString(s.color);
  return {
    officialTemplateId: trimmedString(s.officialTemplateId),
    officialTemplateVersion: Number.isFinite(Number(s.officialTemplateVersion)) && s.officialTemplateVersion !== null
      ? Number(s.officialTemplateVersion)
      : undefined,
    name: trimmedString(s.name) ?? fallbackName,
    brand: trimmedString(s.brand) ?? 'Default',
    // The store keeps only `#rrggbb`; anything else drops to "no colour".
    ...(color ? { color } : {}),
    currencyCode: trimmedString(s.currencyCode)?.toUpperCase() ?? 'USD',
    bottlePrice: finiteOr(s.bottlePrice, 0),
    bottleCapacityMl: finiteOr(s.bottleCapacityMl, 1000),
    resinFamily: (s.resinFamily ?? 'standard') as MaterialProfile['resinFamily'],
    scaleCompensationPct: {
      x: finiteOr(s.scaleCompensationPct?.x, 0),
      y: finiteOr(s.scaleCompensationPct?.y, 0),
      z: finiteOr(s.scaleCompensationPct?.z, 0),
    },
    // Same rule as the store: defaults stay absent, unknown values read as default.
    ...pickBottomToleranceMm(s),
    layerHeightMm: finiteOr(s.layerHeightMm, 0.05),
    normalExposureSec: finiteOr(s.normalExposureSec, 2.5),
    bottomExposureSec: finiteOr(s.bottomExposureSec, 28),
    bottomLayerCount: Number.isFinite(Number(s.bottomLayerCount)) && s.bottomLayerCount !== null
      ? Math.max(1, Math.round(Number(s.bottomLayerCount)))
      : 5,
    liftDistanceMm: finiteOr(s.liftDistanceMm, 6),
    liftSpeedMmMin: finiteOr(s.liftSpeedMmMin, 60),
    retractSpeedMmMin: finiteOr(s.retractSpeedMmMin, 150),
    minimumAaAlphaPercent: Math.max(0, Math.min(100, finiteOr(s.minimumAaAlphaPercent, 35))),
    antiAliasingSettings: s.antiAliasingSettings,
    localSettingsByOutput: s.localSettingsByOutput && typeof s.localSettingsByOutput === 'object'
      ? s.localSettingsByOutput
      : fallbackLocalSettings,
  };
}
