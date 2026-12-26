/**
 * German text for the CLI refusals a headless caller may meet, so an MCP client or API user
 * reads the same reason the app would show.
 *
 * Foot calibration: the CLI tags each refusal with its code (`(foot-calibration-…)`). The German
 * wording is the app's own: the English source text per code comes from the slicing panel
 * (`sliceFailure.ts`) and its translation from the German catalogue (`src/locales/de.po`), both
 * read as data, so a changed wording in the app shows here as well. When either is missing the
 * CLI's English text is passed on unchanged.
 */
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const CODE_RE = /\((foot-calibration-[a-z-]+)\)|\b(foot-calibration-zone-occupied)\b/;

let catalogue: Map<string, string> | null = null;
let sourceByCode: Map<string, string> | null = null;

/** Parses `msgid`/`msgstr` pairs (with continuation lines) from a .po file. */
export function parsePo(text: string): Map<string, string> {
  const out = new Map<string, string>();
  const unquote = (s: string) => JSON.parse(s) as string;
  let id: string | null = null;
  let str: string | null = null;
  let field: 'id' | 'str' | null = null;
  const flush = () => {
    if (id !== null && str !== null && id !== '' && str !== '') out.set(id, str);
    id = null;
    str = null;
    field = null;
  };
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('msgid ')) {
      flush();
      id = unquote(line.slice(6));
      field = 'id';
    } else if (line.startsWith('msgstr ')) {
      str = unquote(line.slice(7));
      field = 'str';
    } else if (line.startsWith('"') && field) {
      if (field === 'id') id = (id ?? '') + unquote(line);
      else str = (str ?? '') + unquote(line);
    } else if (line === '' || line.startsWith('#')) {
      if (str !== null) flush();
    }
  }
  flush();
  return out;
}

let embedded: { po: string; failure: string } | null = null;

/**
 * The installed bundle carries both texts inside (`bundleEntry.ts`), as there is no repo to
 * read them from. Call before the first lookup.
 */
export function useEmbeddedTexts(texts: { po: string; failure: string }): void {
  embedded = texts;
  catalogue = null;
  sourceByCode = null;
}

function load(repoDir: string): void {
  if (catalogue && sourceByCode) return;
  catalogue = new Map();
  sourceByCode = new Map();
  const po = join(repoDir, 'src', 'locales', 'de.po');
  const failure = join(repoDir, 'src', 'features', 'slicing', 'sliceFailure.ts');
  const poText = embedded ? embedded.po : existsSync(po) ? readFileSync(po, 'utf8') : null;
  const failureText = embedded ? embedded.failure : existsSync(failure) ? readFileSync(failure, 'utf8') : null;
  if (poText) catalogue = parsePo(poText);
  if (failureText) {
    for (const m of failureText.matchAll(/'(foot-calibration-[a-z-]+)':\s*msg`((?:[^`\\]|\\.)*)`/g)) {
      sourceByCode.set(m[1], m[2].replace(/\\(.)/g, '$1'));
    }
  }
}

/** The app's German text for a foot calibration refusal code, if known. */
export function germanFootCalibrationText(repoDir: string, code: string): string | null {
  load(repoDir);
  const source = sourceByCode!.get(code);
  return (source && catalogue!.get(source)) || null;
}

/** The app's German text for an English message id (`de.po`), else `fallback`. */
export function germanAppText(repoDir: string, english: string, fallback: string): string {
  load(repoDir);
  return catalogue!.get(english) ?? fallback;
}

/** The panel's notice under „Hive unter breiten Decken“ (shown with every hive result). */
export function hiveNotice(repoDir: string): string {
  return germanAppText(
    repoDir,
    'Off by default. Supports ceilings wider than 12 mm with a hive lattice (0.8 mm walls). Needs more resin, tiny enclosed spots of up to 5 pixels may remain, not yet print-tested.',
    'Standardmäßig aus. Stützt Decken, die breiter als 12 mm sind, mit einem Wabengitter (Wände 0,8 mm). Braucht mehr Harz, es können winzige eingeschlossene Pixelstellen (bis 5 Pixel) bleiben, noch nicht im Druck erprobt.',
  );
}

/** Hive status of `raycraft-hive` → the app's message (null when the hive was built). */
export function hiveStatusText(repoDir: string, status: string, filledShare?: unknown): string | null {
  switch (status) {
    case 'applied':
      return null;
    case 'filled_too_much':
      // The share in whole percent, never below 0 (closing pockets may round a hair under zero).
      return germanAppText(
        repoDir,
        'Computed without hive: the holes reach too few hive cells, so {percent} % of the cavity would have been filled with resin. Move the holes or add more.',
        'Ohne Hive gerechnet: Die Löcher erreichen zu wenige Waben, {percent} % des Hohlraums wären mit Harz gefüllt worden. Löcher verlegen oder weitere setzen.',
      ).replace('{percent}', String(filledPercent(filledShare)));
    case 'punch_refused':
      return germanAppText(repoDir, 'The holes could not be punched into the hive body. Nothing was changed.', 'Die Löcher ließen sich nicht in den Hive-Körper stanzen. Es wurde nichts geändert.');
    case 'blocked_open_face':
      return germanAppText(repoDir, 'Computed without hive: Hive is not available with an open face.', 'Ohne Hive gerechnet: Hive ist mit offener Fläche nicht verfügbar.');
    case 'blocked_mode':
      return germanAppText(repoDir, 'Computed without hive: Hive is only available in the Cavity mode.', 'Ohne Hive gerechnet: Hive gibt es nur im Modus „Cavity“.');
    case 'not_needed':
      return germanAppText(repoDir, 'No hive needed: no unsupported ceiling is wider than one hive cell.', 'Kein Hive nötig: Keine freitragende Decke ist breiter als eine Hive-Zelle.');
    default:
      return germanAppText(repoDir, 'Computed without hive: the hive lattice could not be built.', 'Ohne Hive gerechnet: Das Hive-Gitter ließ sich nicht erzeugen.');
  }
}

/** The app's message for a model scaled unevenly (hive refused). */
export function hiveUnevenScaleText(repoDir: string): string {
  return germanAppText(
    repoDir,
    'Hive needs an evenly scaled model: with uneven scaling its walls would be thinner than set. Scale the model evenly, then apply again.',
    'Hive braucht ein gleichmäßig skaliertes Modell: Bei ungleichmäßiger Skalierung würden die Wände dünner als eingestellt. Modell gleichmäßig skalieren und erneut anwenden.',
  );
}

/** A filled share (0..1) in whole percent, 0 for anything not a finite share above zero. */
export function filledPercent(share: unknown): number {
  return typeof share === 'number' && Number.isFinite(share) && share > 0 ? Math.round(share * 100) : 0;
}

const HIVE_FAILURE_CODES: Record<string, string> = {
  punch_refused: 'die Ablauflöcher ließen sich nicht in den Körper stanzen; ein Ergebnis ohne Ablauflöcher wird nicht ausgegeben, es wurde nichts geändert',
  filled_too_much: 'die Löcher erreichen zu wenige Waben, ein zu großer Teil des Hohlraums wäre mit Harz gefüllt worden; Löcher verlegen oder weitere setzen',
  usage: 'raycraft-hive wurde falsch aufgerufen (interner Fehler des Servers)',
  options_unreadable: 'die Aushöhl-Optionen ließen sich nicht lesen',
  invalid_options: 'die Aushöhl-Optionen sind ungültig',
  input_unreadable: 'das Modell ließ sich nicht lesen oder aushöhlen',
  output_failed: 'das Ergebnis ließ sich nicht schreiben',
};

/**
 * A failed `raycraft-hive` run in German: its JSON answer (`{ok:false, code, message}`) names
 * the reason; the code is translated, the program's detail follows.
 */
export function germanHiveFailure(stdout: string, fallback: string): string {
  const line = stdout.trim().split(/\r?\n/).reverse().find((l) => l.trim().startsWith('{'));
  if (line) {
    try {
      const answer = JSON.parse(line) as { code?: unknown; message?: unknown };
      if (typeof answer.code === 'string') {
        const why = HIVE_FAILURE_CODES[answer.code] ?? `Fehler '${answer.code}'`;
        return `Aushöhlen mit Hive fehlgeschlagen: ${why} (Meldecode ${answer.code}). ${typeof answer.message === 'string' ? answer.message : ''}`.trim();
      }
    } catch {
      // not the program's answer
    }
  }
  return `Aushöhlen mit Hive fehlgeschlagen: ${fallback}`;
}

/**
 * Turns a failed CLI run's message into German where the reason is known. `missing` names the
 * models whose mesh was not staged, with the reason.
 */
export function germanCliError(repoDir: string, message: string, missing: ReadonlyMap<string, string> = new Map()): string {
  const code = CODE_RE.exec(message);
  if (code) {
    const text = germanFootCalibrationText(repoDir, code[1] ?? code[2]);
    if (text) return text;
  }
  const notFound = /Mesh (?:file )?not found for (?:model )?'([^']*)'/.exec(message);
  if (notFound) {
    const name = notFound[1];
    const why = missing.get(name) ?? 'fehlt im Ordner der Szene';
    return `Modell '${name}' steht auf der Platte, die bearbeitet wird, aber seine Datei ${why}. Datei neben die Szene legen oder das Modell ausblenden bzw. auf eine andere Platte stellen.`;
  }
  const notPlain = /Model '([^']*)': mesh reference '([^']*)' is not a plain file name/.exec(message);
  if (notPlain) {
    return `Modell '${notPlain[1]}' steht auf der Platte, die bearbeitet wird, aber sein Verweis '${notPlain[2]}' ist kein einfacher Dateiname im Ordner der Szene. Nur solche Verweise werden gelesen.`;
  }
  return message;
}
