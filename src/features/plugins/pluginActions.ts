import { tauriPluginJobHost, type PluginJobHost } from './pluginAnalysis';

/**
 * Actions contract v2 (`uebergabe/25_vertrag_v2_ai_reiter.md`, protocol.md
 * "Actions"): the renderer half of `plugin_actions_menu`, `plugin_action_start`,
 * `plugin_choices_start` and the `plugin-job-block` event. The host checks the
 * menu, the options and every block; this module only types what arrives and
 * mirrors the option rules so a form can show and check them before a start.
 * Every text is plain text in two languages; nothing here renders HTML.
 */

export const JOB_BLOCK_EVENT = 'dragonfruit://plugin-job-block';

export type Text2 = { en: string; de: string };

/** The text for the UI language; English otherwise. */
export function pickText(text: Text2 | undefined | null, locale: string): string {
  if (!text) return '';
  return locale.toLowerCase().startsWith('de') ? text.de : text.en;
}

export type VisibleIf = { option: string; equals?: unknown; in?: unknown[] };

type OptionBase = {
  id: string;
  label: Text2;
  help?: Text2;
  required?: boolean;
  remember?: boolean;
  visibleIf?: VisibleIf;
};

export type ProfileValue = { source: ProfileSource; id: string } | null;
export type ProfileSource = 'host.printer' | 'host.resin' | 'plugin.list';

export type ActionOption =
  | (OptionBase & { type: 'toggle'; default: boolean })
  | (OptionBase & { type: 'choice'; default: string; choices: { value: string; label: Text2 }[] })
  | (OptionBase & { type: 'number'; default: number; min: number; max: number; step: number; decimals?: number; unit?: string })
  | (OptionBase & { type: 'integer'; default: number; min: number; max: number })
  | (OptionBase & { type: 'text'; default: string; maxLength: number; multiline?: boolean })
  | (OptionBase & { type: 'profile'; default?: ProfileValue; source: ProfileSource; listId?: string });

export type ActionCategory = 'analysis' | 'proposal' | 'history' | 'input';
export type ActionScopeKind = 'all' | 'plates' | 'models' | 'none';

export type MenuGroup = { id: string; order: number; title: Text2 };

export type MenuAction = {
  id: string;
  group: string;
  order: number;
  icon: string;
  title: Text2;
  subtitle?: Text2;
  category: ActionCategory;
  requires: ('sceneRead' | 'meshRead' | 'pluginData')[];
  scopes: ActionScopeKind[];
  defaultScope: ActionScopeKind;
  timeoutS: number;
  needs: string[];
  confirm?: Text2;
  accepts: string[];
  options: ActionOption[];
  /** Shown but not startable (English reason, e.g. an unknown option type). */
  locked?: string;
};

export type ActionsMenu = { groups: MenuGroup[]; actions: MenuAction[]; hidden: { id: string; reason: string }[] };

export type ActionsMenuView = {
  /** `none`: v1 plugin without menu; `invalid`: no menu, package stays; `ok`. */
  state: 'none' | 'invalid' | 'ok';
  menu?: ActionsMenu;
  problems: string[];
  hostFeatures: string[];
};

export type ActionScope =
  | { kind: 'all' }
  | { kind: 'plates'; plateIds: string[] }
  | { kind: 'models'; modelIds: string[] }
  | { kind: 'none' };

export type PrintSettingsAttachment = { kind: 'printSettings'; printer: Record<string, unknown>; resin: Record<string, unknown> };

export type ActionStart = {
  actionId: string;
  options: Record<string, unknown>;
  scope?: ActionScope;
  includeHidden?: boolean;
  locale?: 'de' | 'en';
  /** Only after the user's click in this form (contract §5.2). */
  attachments?: PrintSettingsAttachment[];
  sceneRevisionAtStart?: number | null;
};

export type Rating = 'ok' | 'warn' | 'bad' | 'info' | null;

export type MetricsBlock = {
  type: 'metrics';
  items: { key: string; label: Text2; value: number | boolean | null; unit?: string; decimals?: number; rating?: Rating; help?: Text2; modelId?: string | null }[];
};
export type FindingsBlock = {
  type: 'findings';
  items: { severity: 'info' | 'warning' | 'error'; code: string; text: Text2; modelId?: string | null; locationsRef?: string | null }[];
};
export type TableBlock = {
  type: 'table';
  columns: { key: string; label: Text2; kind: 'number' | 'text' | 'bool'; unit?: string; decimals?: number }[];
  rows: Record<string, number | string | boolean | null>[];
};
export type SeriesBlock = {
  type: 'series';
  x: { kind: 'layer' | 'zMm' | 'index'; label: Text2; unit?: string };
  layerHeightMm?: number;
  lines: { key: string; label: Text2; unit?: string; values: (number | null)[] }[];
  thresholds?: { lineKey: string; value: number; rating?: Rating }[];
};
export type TextBlock = { type: 'text'; paragraphs: Text2[] };
export type ChoicesBlock = { type: 'choices'; items: { value: string; label: Text2 }[] };

type BlockCommon = { id: string; title?: Text2; modelId?: string | null; order?: number };
export type ResultBlock = BlockCommon & (MetricsBlock | FindingsBlock | TableBlock | SeriesBlock | TextBlock | ChoicesBlock);

/** Payload of {@link JOB_BLOCK_EVENT}: one block the host checked. */
export type BlockEvent = { jobId: string; index: number; block: ResultBlock };

/** `JobResultEvent.blocks` of an action job. */
export type BlockCounts = { shown: number; hidden: number; invalid: number };

export async function loadActionsMenu(pluginId: string, host: PluginJobHost = tauriPluginJobHost): Promise<ActionsMenuView> {
  return host.invoke<ActionsMenuView>('plugin_actions_menu', { pluginId });
}

export async function startAction(
  pluginId: string,
  start: ActionStart,
  host: PluginJobHost = tauriPluginJobHost,
): Promise<{ jobId: string; hostSessionId: string }> {
  return host.invoke('plugin_action_start', { pluginId, start });
}

export async function startChoices(
  pluginId: string,
  actionId: string,
  optionId: string,
  locale: 'de' | 'en',
  host: PluginJobHost = tauriPluginJobHost,
): Promise<{ jobId: string; hostSessionId: string }> {
  return host.invoke('plugin_choices_start', { pluginId, actionId, optionId, locale });
}

/** Calls `onBlock` for the blocks of job `jobId` until the returned function runs. */
export async function listenBlocks(
  jobId: string,
  onBlock: (event: BlockEvent) => void,
  host: PluginJobHost = tauriPluginJobHost,
): Promise<() => void> {
  return host.listen<BlockEvent>(JOB_BLOCK_EVENT, (event) => {
    if (event && event.jobId === jobId) onBlock(event);
  });
}

/** Whether the action can be started from this host and with these rights. */
export function actionAvailability(
  action: MenuAction,
  rights: { sceneRead: boolean; meshRead: boolean },
  hasModels: boolean,
): { startable: true } | { startable: false; reason: 'locked' | 'permission' | 'no-models' } {
  if (action.locked) return { startable: false, reason: 'locked' };
  const sceneless = action.scopes.every((scope) => scope === 'none');
  if (sceneless) return { startable: true };
  if (action.requires.includes('sceneRead') && !rights.sceneRead) return { startable: false, reason: 'permission' };
  if (action.requires.includes('meshRead') && !rights.meshRead) return { startable: false, reason: 'permission' };
  if (!hasModels) return { startable: false, reason: 'no-models' };
  return { startable: true };
}

/** The options a form shows, given the current values (`visibleIf`). */
export function visibleOptions(action: MenuAction, values: Record<string, unknown>): ActionOption[] {
  const shown: ActionOption[] = [];
  const current = new Map<string, unknown>();
  for (const option of action.options) {
    const condition = option.visibleIf;
    if (condition) {
      if (!current.has(condition.option)) continue;
      const value = current.get(condition.option);
      const visible = condition.in ? condition.in.some((entry) => entry === value) : value === condition.equals;
      if (!visible) continue;
    }
    shown.push(option);
    current.set(option.id, option.id in values ? values[option.id] : option.default ?? null);
  }
  return shown;
}

/** First problem of one value, mirroring the host's check; `null` = fine. */
export function optionProblem(option: ActionOption, value: unknown): string | null {
  switch (option.type) {
    case 'toggle':
      return typeof value === 'boolean' ? null : 'must be true or false';
    case 'choice':
      return option.choices.some((choice) => choice.value === value) ? null : 'is not one of the choices';
    case 'number': {
      if (typeof value !== 'number' || !Number.isFinite(value)) return 'must be a number';
      if (value < option.min || value > option.max) return `must be within ${option.min}..${option.max}`;
      const steps = (value - option.min) / option.step;
      return Math.abs(steps - Math.round(steps)) <= 1e-9 * Math.max(1, Math.abs(steps)) ? null : `must be on the step ${option.step}`;
    }
    case 'integer':
      if (typeof value !== 'number' || !Number.isInteger(value)) return 'must be a whole number';
      return value < option.min || value > option.max ? `must be within ${option.min}..${option.max}` : null;
    case 'text': {
      if (typeof value !== 'string') return 'must be text';
      if ([...value].length > option.maxLength) return `at most ${option.maxLength} characters`;
      // eslint-disable-next-line no-control-regex
      const control = option.multiline ? /[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/ : /[\u0000-\u001f\u007f-\u009f]/;
      return control.test(value) ? 'contains control characters' : null;
    }
    case 'profile':
      if (value === null || value === undefined) return option.required === false ? null : 'a profile is required';
      return typeof value === 'object' && (value as { source?: unknown }).source === option.source ? null : 'needs a profile';
    default:
      return 'unknown option type';
  }
}

/**
 * Lists of `plugin.list` options (contract §3.1, F1): kept per plugin and
 * action until an `input`/`history` action of that plugin runs again or the
 * user asks to refresh.
 */
export class ChoicesCache {
  private readonly lists = new Map<string, { value: string; label: Text2 }[]>();

  private key(pluginId: string, actionId: string, optionId: string): string {
    return `${pluginId}\u0000${actionId}\u0000${optionId}`;
  }

  get(pluginId: string, actionId: string, optionId: string): { value: string; label: Text2 }[] | undefined {
    return this.lists.get(this.key(pluginId, actionId, optionId));
  }

  set(pluginId: string, actionId: string, optionId: string, items: { value: string; label: Text2 }[]): void {
    this.lists.set(this.key(pluginId, actionId, optionId), items);
  }

  /** After a run of `action`: `input`/`history` runs invalidate the plugin's lists. */
  noteRun(pluginId: string, action: Pick<MenuAction, 'category'>): void {
    if (action.category === 'input' || action.category === 'history') this.refresh(pluginId);
  }

  /** "Refresh": forget every list of the plugin. */
  refresh(pluginId: string): void {
    for (const key of [...this.lists.keys()]) {
      if (key.startsWith(`${pluginId}\u0000`)) this.lists.delete(key);
    }
  }
}

// -------------------------------------------------------------- the menu ----

export type MenuSection = { group: MenuGroup; actions: MenuAction[] };

/**
 * Groups and actions in display order: `order`, then manifest order. Groups
 * without an action are left out; actions of an unknown group were already
 * hidden by the host.
 */
export function menuSections(menu: ActionsMenu): MenuSection[] {
  const byOrder = <T extends { order: number }>(list: T[]) =>
    list.map((entry, index) => ({ entry, index }))
      .sort((left, right) => left.entry.order - right.entry.order || left.index - right.index)
      .map(({ entry }) => entry);
  return byOrder(menu.groups)
    .map((group) => ({ group, actions: byOrder(menu.actions.filter((action) => action.group === group.id)) }))
    .filter((section) => section.actions.length > 0);
}

/** Menu entry ids of plugin actions; RayCraft's own entries have no prefix. */
export const ACTION_ENTRY_PREFIX = 'action:';
export const actionEntryId = (actionId: string) => `${ACTION_ENTRY_PREFIX}${actionId}`;

export function isSceneless(action: Pick<MenuAction, 'scopes'>): boolean {
  return action.scopes.length > 0 && action.scopes.every((scope) => scope === 'none');
}

// ----------------------------------------------------------- the form ----

/** The value a fresh form starts with; `host.*` profiles take the active one. */
export function defaultValue(option: ActionOption, activeProfiles: { printer: string | null; resin: string | null }): unknown {
  if (option.type === 'profile') {
    if (option.source === 'host.printer') return activeProfiles.printer ? { source: option.source, id: activeProfiles.printer } : null;
    if (option.source === 'host.resin') return activeProfiles.resin ? { source: option.source, id: activeProfiles.resin } : null;
    return option.default ?? null;
  }
  return option.default;
}

/** Problems of the shown options, by option id; empty = the start may go. */
export function formProblems(action: MenuAction, values: Record<string, unknown>): Record<string, string> {
  const problems: Record<string, string> = {};
  for (const option of visibleOptions(action, values)) {
    const problem = optionProblem(option, values[option.id] ?? null);
    if (problem) problems[option.id] = problem;
  }
  return problems;
}

/** What goes into `start.options`: only shown options (hidden ones are not sent). */
export function optionsForStart(action: MenuAction, values: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const option of visibleOptions(action, values)) out[option.id] = values[option.id] ?? null;
  return out;
}

/** Rounds a typed number onto the option's grid the way the host does. */
export function snapNumber(option: Extract<ActionOption, { type: 'number' }>, value: number): number {
  const steps = Math.round((value - option.min) / option.step);
  const snapped = option.min + steps * option.step;
  const digits = Math.max(0, Math.min(4, option.decimals ?? 4));
  return Number(Math.min(option.max, Math.max(option.min, snapped)).toFixed(digits));
}

// -------------------------------------------------------- remembering ----

/**
 * Contract §3.4: the last started options per plugin id + action id, kept in
 * RayCraft's own settings (never with the plugin). A stored value counts only
 * while the option still has the same type and the value still checks out
 * (choices, min/max, step); otherwise the default applies.
 */
export const REMEMBERED_OPTIONS_KEY = 'ai-analysis-options-v1';
const MAX_REMEMBERED_ACTIONS = 200;

export type OptionMemory = {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
};

type StoredOptions = Record<string, { type: string; value: unknown }>;

function browserMemory(): OptionMemory | null {
  try {
    return typeof window !== 'undefined' && window.localStorage ? window.localStorage : null;
  } catch {
    return null;
  }
}

function readAll(memory: OptionMemory | null): Record<string, StoredOptions> {
  if (!memory) return {};
  try {
    const parsed: unknown = JSON.parse(memory.getItem(REMEMBERED_OPTIONS_KEY) ?? '{}');
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? parsed as Record<string, StoredOptions> : {};
  } catch {
    return {};
  }
}

function writeAll(memory: OptionMemory | null, all: Record<string, StoredOptions>): void {
  if (!memory) return;
  const keys = Object.keys(all);
  for (const key of keys.slice(0, Math.max(0, keys.length - MAX_REMEMBERED_ACTIONS))) delete all[key];
  try {
    memory.setItem(REMEMBERED_OPTIONS_KEY, JSON.stringify(all));
  } catch {
    // Full or blocked storage: the form still works, it just forgets.
  }
}

const memoryKey = (pluginId: string, actionId: string) => `${pluginId}\u0000${actionId}`;

/** Remembered values that still fit the declaration; the rest stays out. */
export function rememberedOptions(pluginId: string, action: MenuAction, memory: OptionMemory | null = browserMemory()): Record<string, unknown> {
  const stored = readAll(memory)[memoryKey(pluginId, action.id)];
  const out: Record<string, unknown> = {};
  if (!stored || typeof stored !== 'object') return out;
  for (const option of action.options) {
    const entry = stored[option.id];
    if (!entry || entry.type !== option.type) continue;
    if (option.type === 'profile' && option.source !== 'plugin.list') continue; // host.* = always the active profile
    if (optionProblem(option, entry.value) !== null) continue;
    out[option.id] = entry.value;
  }
  return out;
}

export function rememberOptions(pluginId: string, action: MenuAction, values: Record<string, unknown>, memory: OptionMemory | null = browserMemory()): void {
  const stored: StoredOptions = {};
  for (const option of action.options) {
    if (!(option.id in values)) continue;
    if (option.type === 'text' && option.remember === false) continue;
    if (option.type === 'profile' && option.source !== 'plugin.list') continue;
    stored[option.id] = { type: option.type, value: values[option.id] };
  }
  const all = readAll(memory);
  delete all[memoryKey(pluginId, action.id)];
  all[memoryKey(pluginId, action.id)] = stored;
  writeAll(memory, all);
}

export function forgetOptions(pluginId: string, actionId: string, memory: OptionMemory | null = browserMemory()): void {
  const all = readAll(memory);
  if (!(memoryKey(pluginId, actionId) in all)) return;
  delete all[memoryKey(pluginId, actionId)];
  writeAll(memory, all);
}

/**
 * The scope the user last chose per plugin and action, for this program run.
 * The form is rebuilt after every run (and on a tab change), so it lives here.
 */
const chosenScopes = new Map<string, ActionScopeKind>();

/** The remembered scope when the action still offers it, else its default. */
export function rememberedScope(pluginId: string, action: MenuAction): ActionScopeKind {
  if (isSceneless(action)) return 'none';
  const chosen = chosenScopes.get(memoryKey(pluginId, action.id));
  return chosen && action.scopes.includes(chosen) ? chosen : action.defaultScope;
}

export function rememberScope(pluginId: string, actionId: string, kind: ActionScopeKind): void {
  chosenScopes.set(memoryKey(pluginId, actionId), kind);
}

export function forgetScope(pluginId: string, actionId: string): void {
  chosenScopes.delete(memoryKey(pluginId, actionId));
}

/** Contract §5.2: at most one attachment of at most 64 KiB. */
export const MAX_ATTACHMENT_BYTES = 64 * 1024;

export function acceptsPrintSettings(action: MenuAction): boolean {
  return action.accepts.includes('printSettings');
}

/**
 * The `printSettings` attachment: only the `printer` and `resin` objects of
 * `sceneRead` (profile ids, display, pixel size, build volume, resin values).
 * No file paths, network addresses or credentials are in them. `null` when
 * there is no printer or the attachment would exceed 64 KiB.
 */
export function printSettingsAttachment(
  settings: { printer: Record<string, unknown>; resin: Record<string, unknown> } | null,
): PrintSettingsAttachment | null {
  if (!settings) return null;
  const attachment: PrintSettingsAttachment = { kind: 'printSettings', printer: settings.printer, resin: settings.resin };
  return new TextEncoder().encode(JSON.stringify(attachment)).length <= MAX_ATTACHMENT_BYTES ? attachment : null;
}

/** Form values: remembered ones where they still fit, defaults otherwise. */
export function initialFormValues(
  pluginId: string,
  action: MenuAction,
  activeProfiles: { printer: string | null; resin: string | null },
  memory: OptionMemory | null = browserMemory(),
): Record<string, unknown> {
  const remembered = rememberedOptions(pluginId, action, memory);
  const values: Record<string, unknown> = {};
  for (const option of action.options) {
    values[option.id] = option.id in remembered ? remembered[option.id] : defaultValue(option, activeProfiles);
  }
  return values;
}

// ------------------------------------------------------- host errors ----

/**
 * Why the host refused a start, from its error text. The host prefixes the
 * contract's codes (`invalid-options: …`); the rest are fixed sentences.
 */
export type StartRefusal =
  | 'invalid-options'
  | 'unknown-action'
  | 'actions-manifest-invalid'
  | 'invalid-attachment'
  | 'invalid-request'
  | 'locked'
  | 'busy'
  | 'blocked'
  | 'not-installed'
  | 'other';

export function startRefusal(error: unknown): { code: StartRefusal; detail: string } {
  const detail = String(error instanceof Error ? error.message : error ?? '');
  const prefixed = /^(invalid-options|unknown-action|actions-manifest-invalid|invalid-attachment|invalid-request):\s*/.exec(detail);
  if (prefixed) return { code: prefixed[1] as StartRefusal, detail: detail.slice(prefixed[0].length) };
  if (/^action '.*' is locked:/.test(detail)) return { code: 'locked', detail };
  if (/^a job of '.*' is already running/.test(detail)) return { code: 'busy', detail };
  if (/cannot run a job:/.test(detail)) return { code: 'blocked', detail };
  if (/is not installed or not readable/.test(detail)) return { code: 'not-installed', detail };
  return { code: 'other', detail };
}

// ------------------------------------------------------------- blocks ----

/** Blocks in display order: `order` when given, else as they came. */
export function orderedBlocks(events: readonly BlockEvent[]): BlockEvent[] {
  return [...events].sort((left, right) =>
    (left.block.order ?? Number.MAX_SAFE_INTEGER) - (right.block.order ?? Number.MAX_SAFE_INTEGER) || left.index - right.index);
}

const SEVERITY_RANK = { error: 0, warning: 1, info: 2 } as const;

/** Findings by severity (errors first), stable within one severity. */
export function sortedFindings(items: FindingsBlock['items']): FindingsBlock['items'] {
  return items.map((item, index) => ({ item, index }))
    .sort((left, right) => (SEVERITY_RANK[left.item.severity] ?? 3) - (SEVERITY_RANK[right.item.severity] ?? 3) || left.index - right.index)
    .map(({ item }) => item);
}

/** One y scale of a series block: all lines with the same unit share it. */
export type SeriesScale = { unit: string; min: number; max: number; lineKeys: string[] };

/**
 * The y scales of a series block (contract §4): one per unit, in the order the
 * units first appear; thresholds widen the scale of the line they belong to
 * (unknown `lineKey`: left out). A flat range is opened by ±1, a scale without
 * any number keeps `min`/`max` infinite and is not drawn.
 */
export function seriesScales(block: SeriesBlock): { scales: SeriesScale[]; scaleOfLine: Record<string, number> } {
  const scales: SeriesScale[] = [];
  const scaleOfLine: Record<string, number> = {};
  for (const line of block.lines) {
    const unit = line.unit ?? '';
    let index = scales.findIndex((scale) => scale.unit === unit);
    if (index < 0) {
      index = scales.length;
      scales.push({ unit, min: Number.POSITIVE_INFINITY, max: Number.NEGATIVE_INFINITY, lineKeys: [] });
    }
    const scale = scales[index];
    scale.lineKeys.push(line.key);
    scaleOfLine[line.key] = index;
    for (const value of line.values) {
      if (typeof value === 'number' && Number.isFinite(value)) {
        scale.min = Math.min(scale.min, value);
        scale.max = Math.max(scale.max, value);
      }
    }
  }
  for (const threshold of block.thresholds ?? []) {
    const index = scaleOfLine[threshold.lineKey];
    if (index === undefined || !Number.isFinite(threshold.value)) continue;
    scales[index].min = Math.min(scales[index].min, threshold.value);
    scales[index].max = Math.max(scales[index].max, threshold.value);
  }
  for (const scale of scales) {
    if (Number.isFinite(scale.min) && scale.min === scale.max) {
      scale.min -= 1;
      scale.max += 1;
    }
  }
  return { scales, scaleOfLine };
}
