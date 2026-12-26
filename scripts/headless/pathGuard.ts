/**
 * Paths a headless caller (MCP or HTTP) may read and write: only inside the allowed folders.
 *
 * A path is refused when it names a `..` segment, a device or UNC path, an alternate data
 * stream, or when it resolves — after following links, junctions included — to a place outside
 * every allowed folder. A write target that is itself a link (symlink or junction, even one whose
 * target is missing) is refused.
 *
 * Checking a path and then opening it leaves a gap in which a folder could be swapped for a
 * junction. The tools therefore never hand a checked path to another program: inputs are read
 * through `copyVerifiedInput`/`readVerified` (open first, then check that the open file is the
 * file the checked path names), and results are written through `publishFile`/`publishBuffer`
 * (a new file created exclusively beside the target, checked, then renamed over it). What is left
 * is described in docs/reference/headless-mcp-api.md (hard links, a stray temporary file).
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync, existsSync, fstatSync, lstatSync, openSync, readSync, realpathSync, renameSync, statSync, unlinkSync, writeSync,
} from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path';

export type PathPolicy = {
  /** Allowed folders, as real paths (links resolved). */
  readonly roots: readonly string[];
};

export class PathRefusedError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'PathRefusedError';
  }
}

const IS_WINDOWS = process.platform === 'win32';
const COPY_CHUNK = 4 * 1024 * 1024;

function realpath(path: string): string {
  return realpathSync.native(path);
}

function sameOrInside(root: string, candidate: string): boolean {
  const rel = relative(IS_WINDOWS ? root.toLowerCase() : root, IS_WINDOWS ? candidate.toLowerCase() : candidate);
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

function samePath(a: string, b: string): boolean {
  return IS_WINDOWS ? a.toLowerCase() === b.toLowerCase() : a === b;
}

/** Builds the policy from folder names; each must exist and be a folder. */
export function createPathPolicy(folders: readonly string[]): PathPolicy {
  const roots: string[] = [];
  for (const folder of folders) {
    const trimmed = folder.trim();
    if (trimmed.length === 0) continue;
    const absolute = resolve(trimmed);
    if (!existsSync(absolute) || !statSync(absolute).isDirectory()) {
      throw new Error(`Erlaubter Ordner existiert nicht: ${absolute}`);
    }
    roots.push(realpath(absolute));
  }
  if (roots.length === 0) {
    throw new Error('Kein erlaubter Ordner angegeben (RAYCRAFT_HEADLESS_ROOTS).');
  }
  return { roots };
}

function rejectSuspiciousSyntax(input: string): void {
  if (typeof input !== 'string' || input.trim().length === 0) {
    throw new PathRefusedError('Pfad fehlt.');
  }
  if (input.includes('\0')) throw new PathRefusedError('Pfad enthält ein Nullzeichen.');
  const segments = input.split(/[\\/]+/);
  if (segments.includes('..')) {
    throw new PathRefusedError(`Pfad mit '..' ist nicht erlaubt: ${input}`);
  }
  if (IS_WINDOWS) {
    if (/^[\\/]{2}/.test(input)) {
      throw new PathRefusedError(`UNC- und Gerätepfade sind nicht erlaubt: ${input}`);
    }
    // A colon is only allowed as the drive separator (alternate data streams, devices).
    const withoutDrive = input.replace(/^[A-Za-z]:/, '');
    if (withoutDrive.includes(':')) {
      throw new PathRefusedError(`Doppelpunkt im Pfad ist nicht erlaubt: ${input}`);
    }
  }
}

/** A bare file name as a scene stores it: no folder part, no `..`, no drive, stream or device. */
export function isPlainFileName(name: string): boolean {
  return typeof name === 'string'
    && name.length > 0
    && name.length <= 255
    && name !== '.'
    && name !== '..'
    && !/[\\/:\0]/.test(name)
    && basename(name) === name;
}

function containingRoot(policy: PathPolicy, real: string): string | undefined {
  return policy.roots.find((root) => sameOrInside(root, real));
}

/**
 * True when `path` — resolved through every link that exists today, also for parts that do not
 * exist yet — lies in an allowed folder. Used to keep the API token out of reach of the tools.
 */
export function isInsideAllowedFolder(policy: PathPolicy, path: string): boolean {
  let existing = resolve(path);
  const rest: string[] = [];
  while (!existsSync(existing)) {
    const parent = dirname(existing);
    if (parent === existing) break;
    rest.unshift(basename(existing));
    existing = parent;
  }
  const canonical = existsSync(existing) ? join(realpath(existing), ...rest) : resolve(path);
  return containingRoot(policy, canonical) !== undefined;
}

/** The file to read, resolved and inside an allowed folder; it has to exist. */
export function resolveReadPath(policy: PathPolicy, input: string): string {
  rejectSuspiciousSyntax(input);
  const absolute = isAbsolute(input) ? resolve(input) : resolve(policy.roots[0], input);
  if (!existsSync(absolute)) throw new PathRefusedError(`Datei nicht gefunden: ${absolute}`);
  const real = realpath(absolute);
  if (!containingRoot(policy, real)) {
    throw new PathRefusedError(`Pfad liegt außerhalb der erlaubten Ordner: ${absolute}`);
  }
  return real;
}

/**
 * The file to write, inside an allowed folder; its folder has to exist. The target itself may
 * not be a link of any kind — `lstat`, so a link whose target is missing counts too.
 */
export function resolveWritePath(policy: PathPolicy, input: string): string {
  rejectSuspiciousSyntax(input);
  const absolute = isAbsolute(input) ? resolve(input) : resolve(policy.roots[0], input);
  const parent = dirname(absolute);
  if (!existsSync(parent)) throw new PathRefusedError(`Zielordner existiert nicht: ${parent}`);
  const realParent = realpath(parent);
  if (!containingRoot(policy, realParent)) {
    throw new PathRefusedError(`Pfad liegt außerhalb der erlaubten Ordner: ${absolute}`);
  }
  const target = join(realParent, basename(absolute));
  refuseLinkOrFolder(target, absolute);
  return target;
}

function refuseLinkOrFolder(target: string, shown: string): void {
  let info;
  try {
    info = lstatSync(target);
  } catch {
    return; // nothing there yet
  }
  if (info.isSymbolicLink()) {
    throw new PathRefusedError(`Ziel ist eine Verknüpfung (Symlink/Junction), das wird nicht beschrieben: ${shown}`);
  }
  if (info.isDirectory()) {
    throw new PathRefusedError(`Ziel ist ein Ordner, keine Datei: ${shown}`);
  }
}

/** A folder to write into, inside an allowed folder; it has to exist. */
export function resolveWriteFolder(policy: PathPolicy, input: string): string {
  rejectSuspiciousSyntax(input);
  const absolute = isAbsolute(input) ? resolve(input) : resolve(policy.roots[0], input);
  if (!existsSync(absolute) || !statSync(absolute).isDirectory()) {
    throw new PathRefusedError(`Ordner existiert nicht: ${absolute}`);
  }
  const real = realpath(absolute);
  if (!containingRoot(policy, real)) {
    throw new PathRefusedError(`Pfad liegt außerhalb der erlaubten Ordner: ${absolute}`);
  }
  return real;
}

/**
 * Opens a file for reading and proves that the open file is the one the checked path names:
 * after opening, the path is resolved and checked again, and both name the same file (volume
 * and file id). A folder swapped for a junction between check and open is caught either way.
 */
function openVerified(policy: PathPolicy, input: string): { real: string; fd: number; size: number } {
  const real = resolveReadPath(policy, input);
  const fd = openSync(real, 'r');
  try {
    const opened = fstatSync(fd, { bigint: true });
    if (!opened.isFile()) throw new PathRefusedError(`Keine Datei: ${real}`);
    const again = realpath(real);
    if (!containingRoot(policy, again)) {
      throw new PathRefusedError(`Pfad liegt außerhalb der erlaubten Ordner: ${real}`);
    }
    const named = statSync(again, { bigint: true });
    if (named.ino !== opened.ino || named.dev !== opened.dev) {
      throw new PathRefusedError(`Datei wurde während der Prüfung ausgetauscht: ${real}`);
    }
    return { real, fd, size: Number(opened.size) };
  } catch (error) {
    closeSync(fd);
    throw error;
  }
}

/** Reads a checked file into memory (at most `maxBytes`). */
export function readVerified(policy: PathPolicy, input: string, maxBytes: number): { real: string; data: Buffer } {
  const { real, fd, size } = openVerified(policy, input);
  try {
    if (size > maxBytes) throw new PathRefusedError(`Datei zu groß (${size} Bytes, höchstens ${maxBytes}): ${real}`);
    const data = Buffer.alloc(size);
    let done = 0;
    while (done < size) {
      const n = readSync(fd, data, done, size - done, done);
      if (n === 0) break;
      done += n;
    }
    return { real, data: data.subarray(0, done) };
  } finally {
    closeSync(fd);
  }
}

/** Copies a checked file to `destination` (a new file in the job's private folder). */
export function copyVerifiedInput(policy: PathPolicy, input: string, destination: string): string {
  const { real, fd } = openVerified(policy, input);
  try {
    const out = openSync(destination, 'wx');
    try {
      copyFd(fd, out);
    } finally {
      closeSync(out);
    }
    return real;
  } finally {
    closeSync(fd);
  }
}

function copyFd(from: number, to: number): void {
  const chunk = Buffer.alloc(COPY_CHUNK);
  let position = 0;
  for (;;) {
    const n = readSync(from, chunk, 0, chunk.length, position);
    if (n === 0) break;
    let written = 0;
    while (written < n) written += writeSync(to, chunk, written, n - written);
    position += n;
  }
}

/**
 * Writes a result into an allowed folder without ever writing through an existing name: a new
 * file is created exclusively beside the target, checked to lie where it should, and renamed
 * over the target. A link or hard link that already holds the target name is replaced, never
 * followed. Returns the target path.
 */
export function publishFile(policy: PathPolicy, targetInput: string, source: string | Buffer): string {
  const target = resolveWritePath(policy, targetInput);
  const parent = dirname(target);
  const temp = join(parent, `.${basename(target)}.${randomBytes(6).toString('hex')}.raycraft-tmp`);
  let fd: number | undefined = openSync(temp, 'wx');
  let renamed = false;
  try {
    if (typeof source === 'string') {
      const from = openSync(source, 'r');
      try {
        copyFd(from, fd);
      } finally {
        closeSync(from);
      }
    } else {
      let written = 0;
      while (written < source.length) written += writeSync(fd, source, written, source.length - written);
    }
    const created = fstatSync(fd, { bigint: true });
    closeSync(fd);
    fd = undefined;
    // The new file must sit in the checked folder, which must still be inside.
    const realTemp = realpath(temp);
    if (!samePath(dirname(realTemp), parent) || !containingRoot(policy, realTemp)) {
      throw new PathRefusedError(`Zielordner wurde während des Schreibens ausgetauscht: ${parent}`);
    }
    const named = lstatSync(temp, { bigint: true });
    if (named.ino !== created.ino || named.dev !== created.dev) {
      throw new PathRefusedError(`Zwischendatei wurde ausgetauscht: ${temp}`);
    }
    refuseLinkOrFolder(target, target);
    renameSync(temp, target);
    renamed = true;
    return target;
  } finally {
    if (fd !== undefined) closeSync(fd);
    if (!renamed) {
      try {
        unlinkSync(temp);
      } catch {
        // nothing left to remove
      }
    }
  }
}

export function publishBuffer(policy: PathPolicy, targetInput: string, data: Buffer): string {
  return publishFile(policy, targetInput, data);
}
