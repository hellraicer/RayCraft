"use client";

import React from 'react';
import { ChevronDown, type LucideIcon } from 'lucide-react';
import type { Tone } from '@/features/plugins/pluginAnalysisView';

/*
 * Small building blocks of the AI Analysis workspace (status, numbers, issues,
 * folding sections). Plain app tokens only: surfaces, borders, radii and the
 * accent/success/danger colours of the theme, so dark and light both work.
 * Later steps (options, curves, markers) reuse them.
 */

/** The app has no warning token; amber is what the plugin cards already used. */
const WARNING = '#d97706';

export const TONE_COLOR: Record<Tone, string> = {
  neutral: 'var(--text-muted)',
  accent: 'var(--accent)',
  success: 'var(--success)',
  warning: WARNING,
  danger: 'var(--danger)',
  info: 'var(--accent-secondary-action-color)',
};

/** A tinted surface for a tone: same surface and border as cards, a little of the tone mixed in. */
export function toneSurface(tone: Tone): React.CSSProperties {
  if (tone === 'neutral') return { background: 'var(--surface-1)', borderColor: 'var(--border-subtle)' };
  const color = TONE_COLOR[tone];
  return {
    background: `color-mix(in srgb, ${color}, var(--surface-1) 90%)`,
    borderColor: `color-mix(in srgb, ${color}, var(--border-subtle) 55%)`,
  };
}

export const wrapText: React.CSSProperties = { overflowWrap: 'anywhere', whiteSpace: 'pre-wrap' };

/** A small pill: status words, counts, access levels. */
export function Badge({ tone, children, testId }: { tone: Tone; children: React.ReactNode; testId?: string }) {
  return (
    <span
      className="inline-flex max-w-full shrink-0 items-center rounded-full border px-1.5 py-px text-[10.5px] font-semibold leading-4"
      style={{ ...toneSurface(tone), color: tone === 'neutral' ? 'var(--text-muted)' : TONE_COLOR[tone] }}
      data-testid={testId}
    >
      <span className="truncate">{children}</span>
    </span>
  );
}

/** A coloured dot for a status. */
export function StatusDot({ tone, label }: { tone: Tone; label: string }) {
  return (
    <span
      role="img"
      aria-label={label}
      title={label}
      className="inline-block h-2 w-2 shrink-0 rounded-full"
      style={{ background: TONE_COLOR[tone] }}
    />
  );
}

/** The state of a workspace page: icon, one clear word, a sentence, optional time and action. */
export function StatusCard({
  tone,
  icon: Icon,
  word,
  text,
  meta,
  action,
  live = false,
  testId,
}: {
  tone: Tone;
  icon: LucideIcon;
  word: string;
  text?: React.ReactNode;
  meta?: React.ReactNode;
  action?: React.ReactNode;
  /** Announce changes to screen readers (running jobs, results). */
  live?: boolean;
  testId?: string;
}) {
  return (
    <div
      className="rounded-[var(--radius-md)] border p-2.5"
      style={toneSurface(tone)}
      role={live ? 'status' : undefined}
      aria-live={live ? 'polite' : undefined}
      data-testid={testId}
      data-tone={tone}
    >
      <div className="flex items-start gap-2">
        <Icon className="mt-0.5 h-4 w-4 shrink-0" style={{ color: TONE_COLOR[tone] }} aria-hidden />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline justify-between gap-x-2">
            <span className="text-sm font-semibold" style={{ color: 'var(--text-strong)' }} data-role="status-word">{word}</span>
            {meta && <span className="ui-meta text-[11px]" style={{ color: 'var(--text-muted)' }}>{meta}</span>}
          </div>
          {text && <div className="mt-0.5 text-xs leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }}>{text}</div>}
          {action && <div className="mt-2">{action}</div>}
        </div>
      </div>
    </div>
  );
}

/** One figure with a label. Only for values that were actually measured or reported. */
export function MetricTile({ label, title, value, sub, tone = 'neutral', testId, wide = false }: {
  /** Room for a unit (plugin figures): two tiles per row in the side panel instead of three. */
  wide?: boolean;
  title?: string;
  label: string;
  value: React.ReactNode;
  sub?: React.ReactNode;
  tone?: Tone;
  testId?: string;
}) {
  return (
    <div
      className={`${wide ? 'min-w-[112px] basis-[112px]' : 'min-w-[84px] basis-[84px]'} flex-1 rounded-[var(--radius-sm)] border px-2 py-1.5`}
      style={{ background: 'var(--surface-1)', borderColor: 'var(--border-subtle)' }}
      data-testid={testId}
      title={title}
    >
      <div className="truncate text-[11px] font-medium" style={{ color: 'var(--text-muted)' }}>{label}</div>
      <div
        className="truncate text-base font-semibold leading-tight tabular-nums"
        style={{ color: tone === 'neutral' ? 'var(--text-strong)' : TONE_COLOR[tone] }}
      >
        {value}
      </div>
      {sub && <div className="truncate text-[11px]" style={{ color: 'var(--text-muted)' }}>{sub}</div>}
    </div>
  );
}

/** One finding: severity icon, title, sentence, optional source line and action. */
export function IssueCard({ tone, icon: Icon, title, children, source, action, testId }: {
  tone: Tone;
  icon: LucideIcon;
  title: React.ReactNode;
  children?: React.ReactNode;
  source?: React.ReactNode;
  action?: React.ReactNode;
  testId?: string;
}) {
  return (
    <li
      className="list-none rounded-[var(--radius-sm)] border p-2"
      style={{ background: 'var(--surface-1)', borderColor: 'var(--border-subtle)', borderLeft: `3px solid ${TONE_COLOR[tone]}` }}
      data-testid={testId}
    >
      <div className="flex items-start gap-2">
        <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0" style={{ color: TONE_COLOR[tone] }} aria-hidden />
        <div className="min-w-0 flex-1 text-xs">
          <div className="font-semibold" style={{ ...wrapText, color: 'var(--text-strong)' }}>{title}</div>
          {children && <div className="mt-0.5 leading-snug" style={{ ...wrapText, color: 'var(--text-muted)' }}>{children}</div>}
          {source && <div className="mt-1 text-[11px]" style={{ ...wrapText, color: 'var(--text-muted)' }}>{source}</div>}
          {action && <div className="mt-1.5">{action}</div>}
        </div>
      </div>
    </li>
  );
}

/** A titled block that folds; closed by default for details. Keyboard: the header is a button. */
export function Section({ title, icon: Icon, defaultOpen = false, children, testId, meta }: {
  title: string;
  icon?: LucideIcon;
  defaultOpen?: boolean;
  children: React.ReactNode;
  testId?: string;
  meta?: React.ReactNode;
}) {
  const [open, setOpen] = React.useState(defaultOpen);
  const bodyId = React.useId();
  return (
    <div className="rounded-[var(--radius-sm)] border" style={{ borderColor: 'var(--border-subtle)' }} data-testid={testId}>
      <button
        type="button"
        className="flex w-full items-center gap-1.5 rounded-[var(--radius-sm)] px-2 py-1.5 text-left text-xs font-semibold focus-visible:outline focus-visible:outline-2"
        style={{ color: 'var(--text-strong)', outlineColor: 'var(--accent)' }}
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((value) => !value)}
      >
        {Icon && <Icon className="h-3.5 w-3.5 shrink-0" style={{ color: 'var(--text-muted)' }} aria-hidden />}
        <span className="min-w-0 flex-1 truncate">{title}</span>
        {meta}
        <ChevronDown
          className="h-3.5 w-3.5 shrink-0 transition-transform"
          style={{ color: 'var(--text-muted)', transform: open ? 'rotate(180deg)' : undefined }}
          aria-hidden
        />
      </button>
      {open && <div id={bodyId} className="px-2 pb-2 text-xs" style={{ color: 'var(--text-muted)' }}>{children}</div>}
    </div>
  );
}

/** A label/value list for technical details. */
export function FactList({ facts }: { facts: Array<[string, React.ReactNode]> }) {
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5">
      {facts.map(([label, value]) => (
        <React.Fragment key={label}>
          <dt className="whitespace-nowrap">{label}</dt>
          <dd className="min-w-0 font-mono text-[11px]" style={{ ...wrapText, color: 'var(--text-strong)' }}>{value}</dd>
        </React.Fragment>
      ))}
    </dl>
  );
}
