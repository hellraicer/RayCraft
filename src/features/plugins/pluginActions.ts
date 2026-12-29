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
