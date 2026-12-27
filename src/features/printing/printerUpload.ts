/**
 * The name a print file goes to the printer under: the artifact's own name, extension
 * included. Only a name without one takes the output format's extension.
 */
export function resolveUploadFileName(outputName: string, outputFormatExtension: string | null): string {
  const name = outputName.trim();
  if (/.\.[a-z0-9]+$/i.test(name)) return name;
  const extension = (outputFormatExtension ?? '').trim().replace(/^\./, '');
  return extension ? `${name}.${extension}` : name;
}

/** Network modes whose uploads are only complete once the printer lists the file. */
const CONFIRMED_UPLOAD_MODES: ReadonlySet<string> = new Set(['sdcp']);

export function requiresUploadConfirmation(networkMode: string | null | undefined): boolean {
  return CONFIRMED_UPLOAD_MODES.has((networkMode ?? '').trim().toLowerCase());
}

/**
 * A plate may be offered for printing, and auto-started, once the printer confirmed the file.
 * Modes without confirmation keep the plate the upload resolved.
 */
export function readyPlateIdAfterUpload(
  fileConfirmed: boolean,
  plateId: number | null,
  confirmationRequired = true,
): number | null {
  return fileConfirmed || !confirmationRequired ? plateId : null;
}
