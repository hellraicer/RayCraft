/**
 * Triangle soups for the native hollow and punch passes: the format the app hands the native
 * side (little-endian f32, nine values per triangle), read from a binary STL in file order.
 */
import { readFileSync } from 'node:fs';
import { extname } from 'node:path';

export type Bounds = { min: [number, number, number]; max: [number, number, number] };

/** Soup of a binary STL (file order) or of a `.bin` soup file. */
export function readSoup(path: string): Float32Array {
  const ext = extname(path).toLowerCase();
  const bytes = readFileSync(path);
  if (ext === '.bin' || ext === '.f32') {
    if (bytes.length % 36 !== 0) throw new Error(`${path}: keine Dreiecksliste (Länge ${bytes.length} nicht durch 36 teilbar)`);
    const copy = new Uint8Array(bytes.length);
    copy.set(bytes);
    return new Float32Array(copy.buffer);
  }
  if (ext !== '.stl') {
    throw new Error(`${path}: nur binäre STL oder .bin. Andere Formate zuerst mit modell_reparieren als STL schreiben.`);
  }
  if (bytes.length < 84) throw new Error(`${path}: STL zu kurz`);
  const count = bytes.readUInt32LE(80);
  if (count === 0 || 84 + count * 50 !== bytes.length) {
    throw new Error(`${path}: keine binäre STL (ASCII-STL zuerst mit modell_reparieren umschreiben)`);
  }
  const soup = new Float32Array(count * 9);
  for (let t = 0; t < count; t += 1) {
    const at = 84 + t * 50 + 12;
    for (let k = 0; k < 9; k += 1) soup[t * 9 + k] = bytes.readFloatLE(at + k * 4);
  }
  return soup;
}

export function soupBounds(soup: Float32Array): Bounds {
  const min: [number, number, number] = [Infinity, Infinity, Infinity];
  const max: [number, number, number] = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < soup.length; i += 3) {
    for (let a = 0; a < 3; a += 1) {
      const v = soup[i + a];
      if (v < min[a]) min[a] = v;
      if (v > max[a]) max[a] = v;
    }
  }
  return { min, max };
}

export function soupBytes(soup: Float32Array): Buffer {
  return Buffer.from(soup.buffer, soup.byteOffset, soup.byteLength);
}
