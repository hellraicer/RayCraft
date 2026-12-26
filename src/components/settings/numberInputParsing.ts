/**
 * Text handling of the settings number inputs (`LabeledNumberInput`).
 * Kept free of React so the rules can be unit-tested.
 */

/**
 * Whether the text a user is typing may be taken into the field.
 *
 * A minus sign is only meaningful when the field accepts negative values
 * (`min < 0`), and then only as the first character. Everywhere else it is
 * refused, as before.
 */
export function isTypedTextAccepted(text: string, min: number): boolean {
  if (!text.includes('-')) return true;
  return min < 0 && text.lastIndexOf('-') === 0;
}

/**
 * Turns typed text into the string handed to `Number()`.
 *
 * With `acceptDecimalComma`, a single comma between digits is read as the
 * decimal point (`0,25` is `0.25`). Text that holds both a comma and a point,
 * or several commas, is left alone and therefore stays invalid.
 */
export function normalizeNumberText(text: string, acceptDecimalComma: boolean): string {
  const trimmed = text.trim();
  if (acceptDecimalComma && /^-?\d*,\d*$/.test(trimmed)) return trimmed.replace(',', '.');
  return trimmed;
}
