/**
 * Reads a GOO print file (Elegoo, big-endian header, 0x55 RLE layers) without the app: the
 * header fields a check needs and one layer as grey pixels. Field order follows the encoder in
 * `plugins/elegoo/slicing/rust/goo_encoder.rs`, the RLE grammar its decoder `decode_goo_rle`
 * (`encoder_impl.rs`). Read only.
 */
import { deflateSync, crc32 } from 'node:zlib';

type FieldType = `s${number}` | `b${number}` | 'H' | 'I' | 'B' | 'f';
type Field = readonly [string, FieldType];

const HEADER_PRE: readonly Field[] = [
  ['Version', 's4'], ['Magic', 'b8'], ['SoftwareInfo', 's32'], ['SoftwareVersion', 's24'],
  ['FileCreateTime', 's24'], ['MachineName', 's32'], ['MachineType', 's32'], ['ProfileName', 's32'],
  ['AntiAliasingLevel', 'H'], ['GreyLevel', 'H'], ['BlurLevel', 'H'],
];
const SMALL_PREVIEW = 26912;
const LARGE_PREVIEW = 168200;
const HEADER_POST: readonly Field[] = [
  ['LayerCount', 'I'], ['ResolutionX', 'H'], ['ResolutionY', 'H'], ['MirrorX', 'B'], ['MirrorY', 'B'],
  ['DisplayWidth', 'f'], ['DisplayHeight', 'f'], ['MachineZ', 'f'], ['LayerHeight', 'f'],
  ['ExposureTime', 'f'], ['DelayMode', 'B'], ['LightOffDelay', 'f'],
  ['BottomWaitTimeAfterCure', 'f'], ['BottomWaitTimeAfterLift', 'f'], ['BottomWaitTimeBeforeCure', 'f'],
  ['WaitTimeAfterCure', 'f'], ['WaitTimeAfterLift', 'f'], ['WaitTimeBeforeCure', 'f'],
  ['BottomExposureTime', 'f'], ['BottomLayerCount', 'I'],
  ['BottomLiftHeight', 'f'], ['BottomLiftSpeed', 'f'], ['LiftHeight', 'f'], ['LiftSpeed', 'f'],
  ['BottomRetractHeight', 'f'], ['BottomRetractSpeed', 'f'], ['RetractHeight', 'f'], ['RetractSpeed', 'f'],
  ['BottomLiftHeight2', 'f'], ['BottomLiftSpeed2', 'f'], ['LiftHeight2', 'f'], ['LiftSpeed2', 'f'],
  ['BottomRetractHeight2', 'f'], ['BottomRetractSpeed2', 'f'], ['RetractHeight2', 'f'], ['RetractSpeed2', 'f'],
  ['BottomLightPWM', 'H'], ['LightPWM', 'H'], ['PerLayerSettings', 'B'], ['PrintTime', 'I'],
  ['Volume', 'f'], ['MaterialGrams', 'f'], ['MaterialCost', 'f'], ['PriceCurrencySymbol', 's8'],
  ['LayerDefAddress', 'I'], ['GrayScaleLevel', 'B'], ['TransitionLayerCount', 'H'],
];
const LAYER: readonly Field[] = [
  ['Pause', 'H'], ['PausePositionZ', 'f'], ['PositionZ', 'f'], ['ExposureTime', 'f'], ['LightOffDelay', 'f'],
  ['WaitTimeAfterCure', 'f'], ['WaitTimeAfterLift', 'f'], ['WaitTimeBeforeCure', 'f'],
  ['LiftHeight', 'f'], ['LiftSpeed', 'f'], ['LiftHeight2', 'f'], ['LiftSpeed2', 'f'],
  ['RetractHeight', 'f'], ['RetractSpeed', 'f'], ['RetractHeight2', 'f'], ['RetractSpeed2', 'f'],
  ['LightPWM', 'H'], ['Delimiter', 'b2'], ['DataLength', 'I'],
];

export type GooFields = Record<string, string | number>;

function readFields(buf: Buffer, start: number, fields: readonly Field[]): { out: GooFields; pos: number } {
  const out: GooFields = {};
  let pos = start;
  for (const [name, type] of fields) {
    if (type.startsWith('s') || type.startsWith('b')) {
      const n = Number(type.slice(1));
      const raw = buf.subarray(pos, pos + n);
      out[name] = type.startsWith('s') ? raw.toString('latin1').split('\0')[0] : raw.toString('hex');
      pos += n;
    } else if (type === 'H') {
      out[name] = buf.readUInt16BE(pos); pos += 2;
    } else if (type === 'I') {
      out[name] = buf.readUInt32BE(pos); pos += 4;
    } else if (type === 'B') {
      out[name] = buf.readUInt8(pos); pos += 1;
    } else {
      out[name] = Math.round(buf.readFloatBE(pos) * 1e6) / 1e6; pos += 4;
    }
  }
  return { out, pos };
}

export type GooFile = {
  header: GooFields;
  /** Byte offset and RLE length of every layer. */
  layers: Array<{ fields: GooFields; dataOffset: number; dataLength: number }>;
};

/**
 * Limits for files from outside: a header may claim any resolution up to 65535 × 65535 (4 GB per
 * layer). Real printers stay far below (16K: 15120 × 6230 ≈ 94 M pixels).
 */
export const GOO_MAX_SIDE_PX = 32768;
export const GOO_MAX_PIXELS = 200_000_000;
const LAYER_DEF_BYTES = 70;

export function parseGoo(buf: Buffer): GooFile {
  const version = buf.subarray(0, 4).toString('latin1');
  if (!/^V\d\.\d$/.test(version)) throw new Error(`Keine GOO-Datei (Version '${version}')`);
  const minHeader = 194 + SMALL_PREVIEW + 2 + LARGE_PREVIEW + 2 + 167;
  if (buf.length < minHeader) throw new Error(`GOO-Datei zu kurz für den Kopf (${buf.length} Bytes)`);
  const pre = readFields(buf, 0, HEADER_PRE);
  const afterPreviews = pre.pos + SMALL_PREVIEW + 2 + LARGE_PREVIEW + 2;
  const post = readFields(buf, afterPreviews, HEADER_POST);
  const header = { ...pre.out, ...post.out };
  const width = Number(header.ResolutionX);
  const height = Number(header.ResolutionY);
  if (width < 1 || height < 1 || width > GOO_MAX_SIDE_PX || height > GOO_MAX_SIDE_PX || width * height > GOO_MAX_PIXELS) {
    throw new Error(`GOO-Auflösung ${width} × ${height} wird nicht gelesen (höchstens ${GOO_MAX_SIDE_PX} je Seite und ${GOO_MAX_PIXELS / 1e6} Mio. Pixel).`);
  }
  const layerCount = Number(header.LayerCount);
  // Every layer needs at least its definition and a delimiter, so the count is bounded by the size.
  if (layerCount > Math.floor(buf.length / (LAYER_DEF_BYTES + 2))) {
    throw new Error(`GOO-Kopf nennt ${layerCount} Schichten, die Datei ist dafür zu kurz.`);
  }
  const layers: GooFile['layers'] = [];
  let p = Number(header.LayerDefAddress);
  for (let i = 0; i < layerCount; i += 1) {
    if (p + LAYER_DEF_BYTES > buf.length) throw new Error(`GOO-Datei zu kurz bei Schicht ${i}`);
    const def = readFields(buf, p, LAYER);
    const dataLength = Number(def.out.DataLength);
    if (def.pos + dataLength + 2 > buf.length) throw new Error(`GOO-Datei zu kurz für die Daten von Schicht ${i}`);
    layers.push({ fields: def.out, dataOffset: def.pos, dataLength });
    p = def.pos + dataLength + 2;
  }
  return { header, layers };
}

/** Decodes one layer's RLE into grey pixels (row-major, ResolutionX × ResolutionY). */
export function decodeGooLayer(buf: Buffer, file: GooFile, index: number): Uint8Array {
  const layer = file.layers[index];
  if (!layer) throw new Error(`Schicht ${index} gibt es nicht (0–${file.layers.length - 1})`);
  const width = Number(file.header.ResolutionX);
  const height = Number(file.header.ResolutionY);
  const expected = width * height;
  const data = buf.subarray(layer.dataOffset, layer.dataOffset + layer.dataLength);
  if (data.length < 2 || data[0] !== 0x55) throw new Error(`Schicht ${index}: RLE ohne 0x55`);
  const payload = data.subarray(1, data.length - 1);
  let sum = 0;
  for (const b of payload) sum = (sum + b) & 0xff;
  if (((~sum) & 0xff) !== data[data.length - 1]) throw new Error(`Schicht ${index}: Prüfsumme falsch`);

  const pixels = new Uint8Array(expected);
  let n = 0;
  let previous = 0;
  let i = 0;
  while (i < payload.length && n < expected) {
    const byte0 = payload[i++];
    const type = byte0 >> 6;
    if (type === 0b10) {
      const diff = byte0 & 0x0f;
      const color = byte0 & 0x20 ? (previous - diff) & 0xff : (previous + diff) & 0xff;
      let stride = 1;
      if (byte0 & 0x10) {
        if (i >= payload.length) break;
        stride = payload[i++];
      }
      const end = Math.min(expected, n + stride);
      pixels.fill(color, n, end);
      n = end;
      previous = color;
      continue;
    }
    let color: number;
    if (type === 0b00) color = 0x00;
    else if (type === 0b11) color = 0xff;
    else {
      if (i >= payload.length) break;
      color = payload[i++];
    }
    const extLen = (byte0 >> 4) & 0x3;
    if (i + extLen > payload.length) break;
    let run = byte0 & 0x0f;
    for (let k = 0; k < extLen; k += 1) run |= payload[i + k] << (4 + 8 * (extLen - 1 - k));
    i += extLen;
    const end = Math.min(expected, n + run);
    pixels.fill(color, n, end);
    n = end;
    previous = color;
  }
  return pixels;
}

export type LayerStats = {
  layer: number;
  litPixels: number;
  /** Sum of grey values / 255: the area in full pixels, anti-aliasing included. */
  coveragePx: number;
  areaMm2: number;
  bbox: { xMin: number; yMin: number; xMax: number; yMax: number } | null;
  positionZMm: number;
  exposureS: number;
};

export function layerStats(file: GooFile, index: number, pixels: Uint8Array): LayerStats {
  const width = Number(file.header.ResolutionX);
  const height = Number(file.header.ResolutionY);
  let lit = 0;
  let sum = 0;
  let xMin = width; let yMin = height; let xMax = -1; let yMax = -1;
  for (let y = 0; y < height; y += 1) {
    const row = y * width;
    for (let x = 0; x < width; x += 1) {
      const v = pixels[row + x];
      if (v === 0) continue;
      lit += 1;
      sum += v;
      if (x < xMin) xMin = x;
      if (x > xMax) xMax = x;
      if (y < yMin) yMin = y;
      if (y > yMax) yMax = y;
    }
  }
  const pxArea = (Number(file.header.DisplayWidth) / width) * (Number(file.header.DisplayHeight) / height);
  return {
    layer: index,
    litPixels: lit,
    coveragePx: Math.round((sum / 255) * 100) / 100,
    areaMm2: Math.round((sum / 255) * pxArea * 1000) / 1000,
    bbox: lit > 0 ? { xMin, yMin, xMax, yMax } : null,
    positionZMm: Number(file.layers[index].fields.PositionZ),
    exposureS: Number(file.layers[index].fields.ExposureTime),
  };
}

/** An 8-bit greyscale PNG of a layer, for looking at it. */
export function encodeGreyPng(width: number, height: number, pixels: Uint8Array): Buffer {
  const raw = Buffer.alloc((width + 1) * height);
  for (let y = 0; y < height; y += 1) {
    raw[y * (width + 1)] = 0;
    raw.set(pixels.subarray(y * width, (y + 1) * width), y * (width + 1) + 1);
  }
  const chunk = (type: string, data: Buffer): Buffer => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length);
    const td = Buffer.concat([Buffer.from(type, 'latin1'), data]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(td) >>> 0);
    return Buffer.concat([len, td, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; ihdr[9] = 0; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', deflateSync(raw, { level: 6 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}
