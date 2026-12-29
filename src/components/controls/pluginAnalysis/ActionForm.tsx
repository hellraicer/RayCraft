"use client";

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { AlertTriangle, Loader2, Play, RefreshCw, RotateCcw } from 'lucide-react';
import { Button, Input, Toggle } from '@/components/atoms';
import {
  getActiveMaterialProfile,
  getActivePrinterProfile,
  getProfileStoreServerSnapshot,
  getProfileStoreSnapshot,
  subscribeToProfileStore,
} from '@/features/profiles/profileStore';
import {
  acceptsPrintSettings,
  forgetOptions,
  forgetScope,
  formProblems,
  initialFormValues,
  isSceneless,
  optionsForStart,
  pickText,
  printSettingsAttachment,
  rememberedScope,
  rememberScope,
  snapNumber,
  visibleOptions,
  type ActionOption,
  type ActionScope,
  type ActionScopeKind,
  type MenuAction,
} from '@/features/plugins/pluginActions';
import { choiceListKey, type PluginAnalysisState, type PluginAnalysisStore } from '@/features/plugins/pluginAnalysis';
import { describePrintSettings } from '@/features/plugins/sceneReadSnapshot';
import { TONE_COLOR, toneSurface, wrapText } from './AnalysisBlocks';
import { unitSymbol } from './ResultBlocks';

/*
 * The options form of one action (actions contract v2 §3): every option type,
 * `visibleIf`, the checks the host makes again, the scope, the confirmation of
 * destructive actions and the start. Labels and help are the plugin's plain text.
 */

const OPTIONS_LABEL = msg`Options`;
const RESET_LABEL = msg`Reset options`;
const SCOPE_LABEL = msg({ message: 'Range', context: 'AI Analysis: which part of the scene an action works on' });
const SCOPE_WORD: Record<Exclude<ActionScopeKind, 'none'>, MessageDescriptor> = {
  all: msg({ message: 'Whole scene', context: 'AI Analysis scope' }),
  plates: msg({ message: 'Current plate', context: 'AI Analysis scope' }),
  models: msg({ message: 'Selected models', context: 'AI Analysis scope' }),
};
const NO_SELECTION = msg`Select at least one model in the scene for this range.`;
const NO_PLATE = msg`There is no current plate.`;
const START_LABEL = msg({ message: 'Start', context: 'AI Analysis: start an action' });
const CONFIRM_TITLE = msg`Please confirm`;
const CONFIRM_YES = msg`Start anyway`;
const CONFIRM_NO = msg`Back`;
const FIX_FIRST = msg`Check the marked options first.`;
const NONE_CHOICE = msg({ message: 'None', context: 'AI Analysis: no entry chosen in a list' });
const CHOOSE = msg({ message: 'Choose…', context: 'AI Analysis: placeholder of a list' });
const LIST_LOADING = msg`Loading the list…`;
const LIST_EMPTY = msg`The plugin has no entries for this list yet.`;
const LIST_FAILED = msg`The list could not be loaded.`;
const LIST_BUSY = msg`Another job is running. Load the list again when it has finished.`;
const LIST_REFRESH = msg`Load the list again`;
const ACTIVE_PROFILE = msg`Active profile`;
const NO_ACTIVE_PROFILE = msg`No active profile`;
const REQUIRED_MISSING = msg`Please choose an entry.`;
const NOT_A_NUMBER = msg`Enter a number.`;
const NOT_WHOLE = msg`Enter a whole number.`;
const CONTROL_CHARS = msg`Contains characters that are not allowed.`;
const NOT_A_CHOICE = msg`Choose one of the entries.`;
const ATTACH_TITLE = msg({ message: 'Attachment', context: 'AI Analysis: data RayCraft hands to the plugin with this start' });
const ATTACH_PRINT_SETTINGS = msg`Attach the current print settings`;
const ATTACH_HELP = msg`Only the printer and resin values RayCraft also shows the plugin with the scene. No file paths, network addresses or credentials. Sent only with this start.`;
const ATTACH_NO_PRINTER = msg`No printer profile is active, so there is nothing to attach.`;
const ATTACH_TOO_LARGE = msg`The print settings are larger than 64 KiB and cannot be attached.`;
const ATTACH_SHOW = msg`Show the values that are sent`;
const attachSummary = (printer: string, resin: string) => msg`Printer: ${printer} · Resin: ${resin}`;
const attachSize = (size: string) => msg`Size: ${size} of at most 64 KiB`;
const NOT_SET = msg({ message: 'none', context: 'AI Analysis: a value that is not set' });
const rangeProblem = (min: string, max: string) => msg`Enter a value from ${min} to ${max}.`;
const stepProblem = (step: string) => msg`Use steps of ${step}.`;
const lengthProblem = (max: number) => msg`At most ${max} characters.`;

type Translate = (descriptor: MessageDescriptor) => string;

/** RayCraft's words for the first problem of an option value. */
function problemText(option: ActionOption, value: unknown, translate: Translate, formatNumber: (value: number) => string): string {
  switch (option.type) {
    case 'number':
      if (typeof value !== 'number' || !Number.isFinite(value)) return translate(NOT_A_NUMBER);
      if (value < option.min || value > option.max) return translate(rangeProblem(formatNumber(option.min), formatNumber(option.max)));
      return translate(stepProblem(formatNumber(option.step)));
    case 'integer':
      if (typeof value !== 'number' || !Number.isInteger(value)) return translate(NOT_WHOLE);
      return translate(rangeProblem(formatNumber(option.min), formatNumber(option.max)));
    case 'text':
      return typeof value === 'string' && [...value].length > option.maxLength ? translate(lengthProblem(option.maxLength)) : translate(CONTROL_CHARS);
    case 'choice':
      return translate(NOT_A_CHOICE);
    default:
      return translate(REQUIRED_MISSING);
  }
}

function useActiveProfiles() {
  const profiles = React.useSyncExternalStore(subscribeToProfileStore, getProfileStoreSnapshot, getProfileStoreServerSnapshot);
  const printer = getActivePrinterProfile(profiles);
  const resin = getActiveMaterialProfile(profiles);
  return React.useMemo(() => ({
    ids: { printer: printer?.id ?? null, resin: resin?.id ?? null },
    names: { printer: printer?.name ?? null, resin: resin?.name ?? null },
    printer,
    resin,
  }), [printer, resin]);
}

const fieldStyle: React.CSSProperties = { borderColor: 'var(--border-subtle)', background: 'var(--surface-1)', color: 'var(--text-strong)' };

function FieldShell({ label, htmlFor, help, problem, unit, children, testId }: {
  label: string;
  htmlFor?: string;
  help?: string;
  problem?: string | null;
  unit?: string;
  children: React.ReactNode;
  testId?: string;
}) {
  return (
    <div className="space-y-1" data-testid={testId}>
      <label htmlFor={htmlFor} className="block text-[11px] font-medium" style={{ ...wrapText, color: 'var(--text-strong)' }}>
        {label}
      </label>
      <div className="flex items-center gap-1.5">
        <div className="min-w-0 flex-1">{children}</div>
        {unit && <span className="shrink-0 text-[11px]" style={{ color: 'var(--text-muted)' }}>{unit}</span>}
      </div>
      {problem && (
        <p className="text-[11px] leading-snug" style={{ ...wrapText, color: 'var(--danger)' }} role="alert" data-role="option-problem">{problem}</p>
      )}
      {help && <p className="text-[11px] leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }} data-role="option-help">{help}</p>}
    </div>
  );
}

function NumberField({ option, value, onChange, id, invalid }: {
  option: Extract<ActionOption, { type: 'number' | 'integer' }>;
  value: unknown;
  onChange: (value: unknown) => void;
  id: string;
  invalid: boolean;
}) {
  const { i18n } = useLingui();
  const [draft, setDraft] = React.useState<string | null>(null);
  // In the user's notation (1,5 in German); typing accepts a comma or a point.
  const digits = option.type === 'number' ? Math.max(0, Math.min(6, option.decimals ?? 6)) : 0;
  const shown = draft ?? (typeof value === 'number' && Number.isFinite(value)
    ? i18n.number(value, { useGrouping: false, maximumFractionDigits: digits })
    : String(value ?? ''));
  return (
    <Input
      id={id}
      type="text"
      inputMode={option.type === 'integer' ? 'numeric' : 'decimal'}
      className="h-8 w-full !text-xs tabular-nums"
      style={fieldStyle}
      aria-invalid={invalid || undefined}
      value={shown}
      onChange={(event) => {
        const raw = event.target.value;
        setDraft(raw);
        const parsed = Number(raw.replace(',', '.'));
        onChange(raw.trim() !== '' && Number.isFinite(parsed) ? parsed : raw);
      }}
      onBlur={() => {
        setDraft(null);
        if (option.type === 'number' && typeof value === 'number' && Number.isFinite(value)) onChange(snapNumber(option, value));
      }}
    />
  );
}

function ChoiceListField({ option, value, onChange, id, store, state, pluginId, action }: {
  option: Extract<ActionOption, { type: 'profile' }>;
  value: unknown;
  onChange: (value: unknown) => void;
  id: string;
  store: PluginAnalysisStore;
  state: PluginAnalysisState;
  pluginId: string;
  action: MenuAction;
}) {
  const { _, i18n } = useLingui();
  const locale = i18n.locale.startsWith('de') ? 'de' : 'en';
  const list = state.choiceLists[choiceListKey(action.id, option.id)];
  const selected = value && typeof value === 'object' ? (value as { id?: string }).id ?? '' : '';
  const busy = !list || list.status === 'loading';
  return (
    <div className="space-y-1">
      <div className="flex items-center gap-1.5">
        <select
          id={id}
          className="ui-select h-8 min-w-0 flex-1 rounded-md border px-2 !text-xs"
          style={fieldStyle}
          value={selected}
          disabled={busy || list.status === 'error'}
          onChange={(event) => onChange(event.target.value ? { source: 'plugin.list', id: event.target.value } : null)}
        >
          <option value="">{option.required === false ? _(NONE_CHOICE) : _(CHOOSE)}</option>
          {(list?.items ?? []).map((item) => (
            <option key={item.value} value={item.value}>{pickText(item.label, i18n.locale)}</option>
          ))}
          {selected && !(list?.items ?? []).some((item) => item.value === selected) && <option value={selected}>{selected}</option>}
        </select>
        <Button
          variant="secondary"
          size="auto"
          className="flex h-8 w-8 shrink-0 items-center justify-center p-0"
          aria-label={_(LIST_REFRESH)}
          title={_(LIST_REFRESH)}
          disabled={busy || Boolean(state.job)}
          onClick={() => { void store.loadChoices(pluginId, action.id, option.id, locale, true); }}
        >
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden /> : <RefreshCw className="h-3.5 w-3.5" aria-hidden />}
        </Button>
      </div>
      {busy && <p className="text-[11px]" style={{ color: 'var(--text-muted)' }} data-role="list-state" data-state="loading">{_(LIST_LOADING)}</p>}
      {list?.status === 'ready' && list.items.length === 0 && (
        <p className="text-[11px]" style={{ color: 'var(--text-muted)' }} data-role="list-state" data-state="empty">{_(LIST_EMPTY)}</p>
      )}
      {list?.status === 'error' && (
        <p className="flex items-start gap-1 text-[11px] leading-snug" style={{ color: TONE_COLOR.warning }} data-role="list-state" data-state="error">
          <AlertTriangle className="mt-px h-3 w-3 shrink-0" aria-hidden />
          <span>{list.detail === 'busy' ? _(LIST_BUSY) : _(LIST_FAILED)}</span>
        </p>
      )}
    </div>
  );
}

function OptionField({ option, value, onChange, problem, store, state, pluginId, action, profileNames }: {
  option: ActionOption;
  value: unknown;
  onChange: (value: unknown) => void;
  problem: string | null;
  store: PluginAnalysisStore;
  state: PluginAnalysisState;
  pluginId: string;
  action: MenuAction;
  profileNames: { printer: string | null; resin: string | null };
}) {
  const { _, i18n } = useLingui();
  const id = `ai-option-${action.id}-${option.id}`;
  const label = pickText(option.label, i18n.locale);
  const help = option.help ? pickText(option.help, i18n.locale) : undefined;
  const testId = `plugin-analysis-option-${option.id}`;

  if (option.type === 'toggle') {
    return (
      <div className="space-y-1" data-testid={testId}>
        <div className="flex items-center justify-between gap-2">
          <span id={`${id}-label`} className="min-w-0 text-[11px] font-medium" style={{ ...wrapText, color: 'var(--text-strong)' }}>{label}</span>
          <Toggle size="sm" checked={value === true} onChange={(checked) => onChange(checked)} aria-labelledby={`${id}-label`} />
        </div>
        {help && <p className="text-[11px] leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }} data-role="option-help">{help}</p>}
      </div>
    );
  }

  let control: React.ReactNode;
  let unit: string | undefined;
  switch (option.type) {
    case 'choice':
      control = (
        <select id={id} className="ui-select h-8 w-full rounded-md border px-2 !text-xs" style={fieldStyle} value={String(value ?? '')} onChange={(event) => onChange(event.target.value)}>
          {option.choices.map((choice) => (
            <option key={choice.value} value={choice.value}>{pickText(choice.label, i18n.locale)}</option>
          ))}
        </select>
      );
      break;
    case 'number':
    case 'integer':
      unit = option.type === 'number' ? unitSymbol(option.unit, _) || undefined : undefined;
      control = <NumberField option={option} value={value} onChange={onChange} id={id} invalid={Boolean(problem)} />;
      break;
    case 'text':
      control = option.multiline ? (
        <textarea
          id={id}
          className="block min-h-[64px] w-full resize-y rounded-md border px-2 py-1.5 text-xs"
          style={fieldStyle}
          maxLength={option.maxLength}
          aria-invalid={Boolean(problem) || undefined}
          value={typeof value === 'string' ? value : ''}
          onChange={(event) => onChange(event.target.value)}
        />
      ) : (
        <Input
          id={id}
          className="h-8 w-full !text-xs"
          style={fieldStyle}
          maxLength={option.maxLength}
          aria-invalid={Boolean(problem) || undefined}
          value={typeof value === 'string' ? value : ''}
          onChange={(event) => onChange(event.target.value)}
        />
      );
      break;
    case 'profile':
      if (option.source === 'plugin.list') {
        control = <ChoiceListField option={option} value={value} onChange={onChange} id={id} store={store} state={state} pluginId={pluginId} action={action} />;
      } else {
        const name = option.source === 'host.printer' ? profileNames.printer : profileNames.resin;
        control = (
          <div id={id} className="flex h-8 items-center gap-1.5 truncate rounded-md border px-2 text-xs" style={{ ...fieldStyle, background: 'var(--surface-2)' }} title={_(ACTIVE_PROFILE)}>
            <span className="truncate">{name ?? _(NO_ACTIVE_PROFILE)}</span>
          </div>
        );
      }
      break;
    default:
      control = null;
  }
  return (
    <FieldShell label={label} htmlFor={option.type === 'profile' && option.source !== 'plugin.list' ? undefined : id} help={help} problem={problem} unit={unit} testId={testId}>
      {control}
    </FieldShell>
  );
}

/** `printer.display.resolutionX = 7680` lines: every value that is sent, under its contract name. */
function flatValues(value: unknown, at: string, out: [string, unknown][]): [string, unknown][] {
  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    for (const [key, item] of Object.entries(value)) flatValues(item, at ? `${at}.${key}` : key, out);
  } else {
    out.push([at, value]);
  }
  return out;
}

/** The `printSettings` attachment (contract §5.2): off until the user ticks it, every value visible. */
function AttachmentField({ attachment, on, onChange, disabled, printerName, resinName }: {
  attachment: ReturnType<typeof printSettingsAttachment>;
  on: boolean;
  onChange: (on: boolean) => void;
  disabled: boolean;
  printerName: string | null;
  resinName: string | null;
}) {
  const { _, i18n } = useLingui();
  const size = attachment ? new TextEncoder().encode(JSON.stringify(attachment)).length : 0;
  const reason = attachment ? null : _(printerName ? ATTACH_TOO_LARGE : ATTACH_NO_PRINTER);
  const shown = (value: unknown) => (value === null || value === undefined
    ? _(NOT_SET)
    : typeof value === 'number' ? i18n.number(value, { maximumFractionDigits: 6 }) : String(value));
  return (
    <div className="space-y-1" data-testid="plugin-analysis-attachment">
      <span className="block text-[11px] font-medium" style={{ color: 'var(--text-strong)' }}>{_(ATTACH_TITLE)}</span>
      <div className="flex items-center justify-between gap-2">
        <span id="ai-attach-print-settings" className="min-w-0 text-[11px]" style={{ ...wrapText, color: 'var(--text-strong)' }}>{_(ATTACH_PRINT_SETTINGS)}</span>
        <Toggle
          size="sm"
          checked={on && attachment !== null}
          disabled={disabled || attachment === null}
          onChange={(checked) => onChange(checked)}
          aria-labelledby="ai-attach-print-settings"
          data-testid="plugin-analysis-attach-print-settings"
        />
      </div>
      <p className="text-[11px] leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }}>{reason ?? _(ATTACH_HELP)}</p>
      {on && attachment && (
        <div className="space-y-1 rounded-md border px-2 py-1.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }} data-testid="plugin-analysis-attachment-content">
          <p className="text-[11px]" style={{ ...wrapText, color: 'var(--text-strong)' }}>
            {_(attachSummary(printerName ?? _(NOT_SET), resinName ?? _(NOT_SET)))}
          </p>
          <p className="text-[11px]" style={{ color: 'var(--text-muted)' }} data-role="attachment-size">
            {_(attachSize(i18n.number(size / 1024, { maximumFractionDigits: 1 }) + ' KiB'))}
          </p>
          <details>
            <summary className="cursor-pointer text-[11px]" style={{ color: 'var(--text-muted)' }}>{_(ATTACH_SHOW)}</summary>
            <dl className="mt-1 grid grid-cols-[minmax(0,1fr)_auto] gap-x-2 gap-y-0.5 text-[10px] tabular-nums" data-role="attachment-values">
              {flatValues({ printer: attachment.printer, resin: attachment.resin }, '', []).map(([key, value]) => (
                <React.Fragment key={key}>
                  <dt className="truncate" style={{ color: 'var(--text-muted)' }} title={key}>{key}</dt>
                  <dd className="text-right" style={{ color: 'var(--text-strong)' }}>{shown(value)}</dd>
                </React.Fragment>
              ))}
            </dl>
          </details>
        </div>
      )}
    </div>
  );
}

function scopeFor(kind: ActionScopeKind, state: PluginAnalysisState): ActionScope | null {
  if (kind === 'none') return { kind: 'none' };
  if (kind === 'all') return { kind: 'all' };
  if (kind === 'plates') return state.scene.activePlateId ? { kind: 'plates', plateIds: [state.scene.activePlateId] } : null;
  return state.scene.selectedModelIds.length > 0 ? { kind: 'models', modelIds: [...state.scene.selectedModelIds] } : null;
}

/** Options, scope, confirmation and the start button of one action. */
export function ActionForm({ store, state, pluginId, action, startable }: {
  store: PluginAnalysisStore;
  state: PluginAnalysisState;
  pluginId: string;
  action: MenuAction;
  /** `false` when the action is locked; the reason is shown above the form. */
  startable: boolean;
}) {
  const { _, i18n } = useLingui();
  const locale: 'de' | 'en' = i18n.locale.startsWith('de') ? 'de' : 'en';
  const profiles = useActiveProfiles();
  const [values, setValues] = React.useState<Record<string, unknown>>(() => initialFormValues(pluginId, action, profiles.ids));
  const [touched, setTouched] = React.useState(false);
  const [confirming, setConfirming] = React.useState(false);
  const sceneless = isSceneless(action);
  const scopeChoices = action.scopes.filter((kind): kind is Exclude<ActionScopeKind, 'none'> => kind !== 'none');
  const [scopeKind, setScopeKindState] = React.useState<ActionScopeKind>(() => rememberedScope(pluginId, action));
  // The form is rebuilt after a run: the chosen scope stays for this program run.
  const setScopeKind = (kind: ActionScopeKind) => {
    setScopeKindState(kind);
    rememberScope(pluginId, action.id, kind);
  };
  const accepts = acceptsPrintSettings(action);
  const [attach, setAttach] = React.useState(false);
  const attachment = React.useMemo(
    () => (accepts ? printSettingsAttachment(describePrintSettings(profiles.printer, profiles.resin)) : null),
    [accepts, profiles.printer, profiles.resin],
  );

  // host.* profiles always follow the active profile (contract F3).
  React.useEffect(() => {
    setValues((current) => {
      let changed = false;
      const next = { ...current };
      for (const option of action.options) {
        if (option.type !== 'profile' || option.source === 'plugin.list') continue;
        const id = option.source === 'host.printer' ? profiles.ids.printer : profiles.ids.resin;
        const wanted = id ? { source: option.source, id } : null;
        if (JSON.stringify(next[option.id]) !== JSON.stringify(wanted)) {
          next[option.id] = wanted;
          changed = true;
        }
      }
      return changed ? next : current;
    });
  }, [action.options, profiles.ids.printer, profiles.ids.resin]);

  // plugin.list options: ask the plugin once when the action is opened (F1).
  const hasLists = action.options.some((option) => option.type === 'profile' && option.source === 'plugin.list');
  React.useEffect(() => {
    if (!hasLists || !startable) return;
    for (const option of action.options) {
      if (option.type === 'profile' && option.source === 'plugin.list') void store.loadChoices(pluginId, action.id, option.id, locale);
    }
  }, [hasLists, startable, store, pluginId, action, locale]);

  const shown = visibleOptions(action, values);
  const problems = formProblems(action, values);
  const formatNumber = (value: number) => i18n.number(value, { maximumFractionDigits: 4 });
  const scope = scopeFor(scopeKind, state);
  const scopeProblem = !sceneless && scope === null ? _(scopeKind === 'plates' ? NO_PLATE : NO_SELECTION) : null;
  const blocked = Object.keys(problems).length > 0 || scopeProblem !== null;
  const running = Boolean(state.job);
  const listLoading = Object.values(state.choiceLists).some((list) => list.status === 'loading');

  const start = () => {
    setTouched(true);
    if (blocked || !startable || running) return;
    if (action.confirm && !confirming) {
      setConfirming(true);
      return;
    }
    setConfirming(false);
    // Built at the click from the profiles active now (contract §5.2), only when ticked.
    const fresh = getProfileStoreSnapshot();
    const sent = attach && accepts
      ? printSettingsAttachment(describePrintSettings(getActivePrinterProfile(fresh), getActiveMaterialProfile(fresh)))
      : null;
    void store.startAction(pluginId, action, optionsForStart(action, values), sceneless ? undefined : scope ?? undefined, locale, sent ? [sent] : []);
  };

  const reset = () => {
    forgetOptions(pluginId, action.id);
    const defaults = initialFormValues(pluginId, action, profiles.ids);
    setValues(defaults);
    forgetScope(pluginId, action.id);
    setScopeKindState(sceneless ? 'none' : action.defaultScope);
    setAttach(false);
    setTouched(false);
    setConfirming(false);
  };

  return (
    <div className="space-y-2" data-testid="plugin-analysis-form">
      {(shown.length > 0 || accepts || (!sceneless && scopeChoices.length > 1)) && (
        <div className="space-y-2 rounded-[var(--radius-sm)] border p-2.5" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}>
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-semibold" style={{ color: 'var(--text-strong)' }}>{_(OPTIONS_LABEL)}</span>
            {action.options.length > 0 && (
              <Button variant="secondary" size="xs" className="gap-1 !text-[11px] !font-medium" onClick={reset} disabled={running} data-testid="plugin-analysis-reset">
                <RotateCcw className="h-3 w-3" aria-hidden />
                {_(RESET_LABEL)}
              </Button>
            )}
          </div>
          {!sceneless && scopeChoices.length > 1 && (
            <FieldShell label={_(SCOPE_LABEL)} htmlFor={`ai-scope-${action.id}`} problem={scopeProblem} testId="plugin-analysis-scope">
              <select
                id={`ai-scope-${action.id}`}
                className="ui-select h-8 w-full rounded-md border px-2 !text-xs"
                style={fieldStyle}
                value={scopeKind}
                onChange={(event) => setScopeKind(event.target.value as ActionScopeKind)}
              >
                {scopeChoices.map((kind) => <option key={kind} value={kind}>{_(SCOPE_WORD[kind])}</option>)}
              </select>
            </FieldShell>
          )}
          {shown.map((option) => (
            <OptionField
              key={option.id}
              option={option}
              value={values[option.id]}
              onChange={(value) => setValues((current) => ({ ...current, [option.id]: value }))}
              problem={problems[option.id] && (touched || option.type !== 'profile' || state.choiceLists[choiceListKey(action.id, option.id)]?.status === 'ready' || state.choiceLists[choiceListKey(action.id, option.id)]?.status === 'error')
                ? problemText(option, values[option.id], _, formatNumber)
                : null}
              store={store}
              state={state}
              pluginId={pluginId}
              action={action}
              profileNames={profiles.names}
            />
          ))}
          {accepts && (
            <AttachmentField
              attachment={attachment}
              on={attach}
              onChange={setAttach}
              disabled={running}
              printerName={profiles.names.printer}
              resinName={profiles.names.resin}
            />
          )}
        </div>
      )}

      {confirming && action.confirm && (
        <div className="rounded-[var(--radius-sm)] border p-2.5" style={toneSurface('warning')} role="alertdialog" aria-labelledby={`ai-confirm-${action.id}`} data-testid="plugin-analysis-confirm">
          <div id={`ai-confirm-${action.id}`} className="flex items-center gap-1.5 text-xs font-semibold" style={{ color: 'var(--text-strong)' }}>
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" style={{ color: TONE_COLOR.warning }} aria-hidden />
            {_(CONFIRM_TITLE)}
          </div>
          <p className="mt-1 text-xs leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }} data-testid="plugin-analysis-confirm-text">{pickText(action.confirm, i18n.locale)}</p>
          <div className="mt-2 flex gap-1.5">
            <Button variant="secondary" size="sm" className="flex-1" onClick={() => setConfirming(false)}>{_(CONFIRM_NO)}</Button>
            <Button variant="tinted-accent" size="sm" className="flex-1" onClick={start} data-testid="plugin-analysis-confirm-yes">{_(CONFIRM_YES)}</Button>
          </div>
        </div>
      )}

      {!running && !confirming && (
        <>
          <Button
            variant="tinted-accent"
            size="sm"
            className="w-full gap-1.5"
            disabled={!startable || listLoading}
            onClick={start}
            data-testid="plugin-analysis-start"
          >
            <Play className="h-3.5 w-3.5" aria-hidden />
            {_(START_LABEL)}
          </Button>
          {touched && blocked && startable && (
            <p className="text-[11px]" style={{ color: 'var(--danger)' }} data-testid="plugin-analysis-form-blocked">{scopeProblem ?? _(FIX_FIRST)}</p>
          )}
        </>
      )}
    </div>
  );
}
