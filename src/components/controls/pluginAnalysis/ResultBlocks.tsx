"use client";

import React from 'react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';
import type { I18n, MessageDescriptor } from '@lingui/core';
import { AlertOctagon, AlertTriangle, Info, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/atoms';
import {
  orderedBlocks,
  pickText,
  seriesScales,
  sortedFindings,
  type BlockEvent,
  type FindingsBlock,
  type MetricsBlock,
  type Rating,
  type SeriesBlock,
  type TableBlock,
  type Text2,
  type TextBlock,
} from '@/features/plugins/pluginActions';
import type { Tone } from '@/features/plugins/pluginAnalysisView';
import { IssueCard, MetricTile, TONE_COLOR, wrapText } from './AnalysisBlocks';

/*
 * The result blocks of an action (actions contract v2 §4): metrics as tiles,
 * findings as cards, tables, series as a simple curve, text as paragraphs.
 * Every string a plugin sends is rendered as a text node: no markup, no links.
 * Units come from the contract's fixed list; an unknown one is left out.
 * Interpolating messages stay at module scope (React Compiler, see the workspace).
 */

const YES = msg({ message: 'Yes', context: 'AI Analysis result value' });
const NO = msg({ message: 'No', context: 'AI Analysis result value' });
const LAYERS_UNIT = msg({ message: 'layers', context: 'AI Analysis unit' });
const FINDINGS_LABEL = msg`Findings`;
const SHOW_FEWER = msg`Show fewer`;
const SHOW_TABLE = msg`Show values as table`;
const SHOW_CURVE = msg`Show curve`;
const moreFindingsMessage = (count: number) => msg`Show ${count} more`;
const moreRowsMessage = (count: number) => msg`Show all ${count} rows`;
const modelMessage = (modelId: string) => msg`Model ${modelId}`;
const curveLabelMessage = (title: string) => msg`Curve: ${title}`;
const rangeMessage = (min: string, max: string) => msg`${min} to ${max}`;
const thresholdMessage = (line: string, value: string) => msg`Limit ${line}: ${value}`;
const AXIS_LEFT = msg({ message: 'left scale', context: 'AI Analysis curve: which y scale a line uses' });
const AXIS_RIGHT = msg({ message: 'right scale', context: 'AI Analysis curve: which y scale a line uses' });
const OWN_SCALE = msg({ message: 'own scale, not labelled', context: 'AI Analysis curve: a third or later y scale' });
const invalidPartsMessage = (count: number) => msg`Invalid result parts, not shown: ${count}`;
const hiddenPartsMessage = (count: number) => msg`Result parts for a newer RayCraft, not shown: ${count}`;

/** Contract §3.2. `count` and `none` show no unit. */
const UNIT_SYMBOL: Record<string, string | MessageDescriptor> = {
  mm: 'mm',
  um: 'µm',
  mm2: 'mm²',
  mm3: 'mm³',
  ml: 'ml',
  g: 'g',
  deg: '°',
  rad: 'rad',
  s: 's',
  min: 'min',
  h: 'h',
  pct: '%',
  mm_s: 'mm/s',
  mm_min: 'mm/min',
  layers: LAYERS_UNIT,
  mw_cm2: 'mW/cm²',
  n: 'N',
  count: '',
  none: '',
};

type Translate = (descriptor: MessageDescriptor) => string;

export function unitSymbol(unit: string | undefined, translate: Translate): string {
  const symbol = unit ? UNIT_SYMBOL[unit] : undefined;
  if (symbol === undefined) return '';
  return typeof symbol === 'string' ? symbol : translate(symbol);
}

export function formatValue(
  value: number | boolean | string | null | undefined,
  decimals: number | undefined,
  unit: string | undefined,
  i18n: I18n,
  translate: Translate,
): string {
  if (value === null || value === undefined) return '–';
  if (typeof value === 'boolean') return translate(value ? YES : NO);
  if (typeof value === 'string') return value;
  const digits = decimals === undefined ? undefined : Math.max(0, Math.min(6, decimals));
  const number = i18n.number(value, digits === undefined ? { maximumFractionDigits: 3 } : { minimumFractionDigits: digits, maximumFractionDigits: digits });
  const symbol = unitSymbol(unit, translate);
  if (!symbol) return number;
  return symbol === '°' || symbol === '%' ? `${number}${symbol === '%' ? ' %' : symbol}` : `${number} ${symbol}`;
}

const RATING_TONE: Record<NonNullable<Rating>, Tone> = { ok: 'success', warn: 'warning', bad: 'danger', info: 'info' };
const SEVERITY_TONE: Record<FindingsBlock['items'][number]['severity'], Tone> = { info: 'info', warning: 'warning', error: 'danger' };
const SEVERITY_ICON: Record<FindingsBlock['items'][number]['severity'], LucideIcon> = { info: Info, warning: AlertTriangle, error: AlertOctagon };

function BlockTitle({ title, locale }: { title?: Text2; locale: string }) {
  if (!title) return null;
  return (
    <div className="text-xs font-semibold" style={{ ...wrapText, color: 'var(--text-strong)' }} data-role="block-title">
      {pickText(title, locale)}
    </div>
  );
}

function MetricsView({ block, locale }: { block: MetricsBlock; locale: string }) {
  const { _, i18n } = useLingui();
  return (
    <div className="flex flex-wrap gap-1.5">
      {block.items.map((item) => {
        const label = pickText(item.label, locale);
        const help = item.help ? pickText(item.help, locale) : '';
        return (
          <MetricTile
            key={item.key}
            label={label}
            title={help ? `${label}: ${help}` : label}
            value={formatValue(item.value, item.decimals, item.unit, i18n, _)}
            tone={item.rating ? RATING_TONE[item.rating] ?? 'neutral' : 'neutral'}
            testId={`plugin-analysis-block-metric-${item.key}`}
            wide
          />
        );
      })}
    </div>
  );
}

const VISIBLE_FINDINGS = 5;

function FindingsView({ block, locale }: { block: FindingsBlock; locale: string }) {
  const { _ } = useLingui();
  const [expanded, setExpanded] = React.useState(false);
  const items = sortedFindings(block.items);
  if (items.length === 0) return null;
  const shown = expanded ? items : items.slice(0, VISIBLE_FINDINGS);
  const hidden = items.length - shown.length;
  return (
    <div className="space-y-1.5">
      <ul className="space-y-1.5" aria-label={_(FINDINGS_LABEL)}>
        {shown.map((item, index) => (
          <IssueCard
            key={`${item.code}-${index}`}
            tone={SEVERITY_TONE[item.severity] ?? 'info'}
            icon={SEVERITY_ICON[item.severity] ?? Info}
            title={pickText(item.text, locale)}
            source={<span className="font-mono">{item.modelId ? `${item.code} · ${_(modelMessage(item.modelId))}` : item.code}</span>}
            testId={`plugin-analysis-finding-${item.code}`}
          />
        ))}
      </ul>
      {items.length > VISIBLE_FINDINGS && (
        <Button variant="secondary" size="sm" className="w-full" aria-expanded={expanded} onClick={() => setExpanded((value) => !value)}>
          {hidden > 0 ? _(moreFindingsMessage(hidden)) : _(SHOW_FEWER)}
        </Button>
      )}
    </div>
  );
}

const VISIBLE_ROWS = 50;

type Column = { key: string; label: string; unit?: string; kind: 'number' | 'text' | 'bool'; decimals?: number };

function ValueTable({ columns, rows, testId }: { columns: Column[]; rows: Record<string, number | string | boolean | null>[]; testId?: string }) {
  const { _, i18n } = useLingui();
  const [all, setAll] = React.useState(false);
  const shown = all ? rows : rows.slice(0, VISIBLE_ROWS);
  return (
    <div className="space-y-1.5">
      <div
        className="custom-scrollbar max-h-72 overflow-auto rounded-[var(--radius-sm)] border"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
        data-testid={testId}
      >
        <table className="w-full border-collapse text-[11px]">
          <thead>
            <tr>
              {columns.map((column) => {
                const symbol = column.kind === 'number' ? unitSymbol(column.unit, _) : '';
                return (
                  <th
                    key={column.key}
                    scope="col"
                    className={`sticky top-0 whitespace-nowrap border-b px-2 py-1 font-semibold ${column.kind === 'number' ? 'text-right' : 'text-left'}`}
                    style={{ background: 'var(--surface-2)', borderColor: 'var(--border-subtle)', color: 'var(--text-strong)' }}
                  >
                    {symbol ? `${column.label} (${symbol})` : column.label}
                  </th>
                );
              })}
            </tr>
          </thead>
          <tbody>
            {shown.map((row, index) => (
              <tr key={index} style={{ borderColor: 'var(--border-subtle)' }} className="border-b last:border-b-0">
                {columns.map((column) => {
                  const value = row[column.key];
                  const text = column.kind === 'number' && typeof value === 'number'
                    ? formatValue(value, column.decimals, undefined, i18n, _)
                    : formatValue(value ?? null, undefined, undefined, i18n, _);
                  return (
                    <td
                      key={column.key}
                      className={`px-2 py-1 align-top ${column.kind === 'number' ? 'text-right tabular-nums whitespace-nowrap' : ''}`}
                      style={{ ...(column.kind === 'text' ? wrapText : {}), color: 'var(--text-strong)' }}
                    >
                      {text}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {rows.length > VISIBLE_ROWS && !all && (
        <Button variant="secondary" size="sm" className="w-full" onClick={() => setAll(true)}>
          {_(moreRowsMessage(rows.length))}
        </Button>
      )}
    </div>
  );
}

function TableView({ block, locale }: { block: TableBlock; locale: string }) {
  const columns = block.columns.map((column) => ({ ...column, label: pickText(column.label, locale) }));
  return <ValueTable columns={columns} rows={block.rows} testId="plugin-analysis-block-table" />;
}

/** Line colours: theme accents first, then fixed hues that read on dark and light. */
const LINE_COLORS = ['var(--accent)', TONE_COLOR.info, TONE_COLOR.warning, TONE_COLOR.success, '#a855f7', '#ec4899', '#14b8a6', '#64748b'];

function SeriesView({ block, locale }: { block: SeriesBlock & { title?: Text2 }; locale: string }) {
  const { _, i18n } = useLingui();
  const [asTable, setAsTable] = React.useState(false);
  const length = Math.max(0, ...block.lines.map((line) => line.values.length));
  const xLabel = pickText(block.x.label, locale);
  // One scale per unit; lines with the same unit share it (contract §4).
  const { scales, scaleOfLine } = seriesScales(block);
  const drawn = (index: number | undefined) => index !== undefined && Number.isFinite(scales[index].min);
  const hasValues = scales.some((scale) => Number.isFinite(scale.min));
  const several = scales.length > 1;
  const colorOfLine = (key: string) => LINE_COLORS[Math.max(0, block.lines.findIndex((line) => line.key === key)) % LINE_COLORS.length];
  /** A scale's colour: its line's when it has one, else neutral. */
  const colorOfScale = (index: number) => (scales[index].lineKeys.length === 1 ? colorOfLine(scales[index].lineKeys[0]) : 'var(--text-strong)');
  const scaleValue = (index: number, value: number) => formatValue(value, 2, scales[index].unit || undefined, i18n, _);

  const width = 300;
  const height = 120;
  const pad = { left: 4, right: 4, top: 6, bottom: 6 };
  const x = (index: number) => pad.left + (length <= 1 ? 0 : (index / (length - 1)) * (width - pad.left - pad.right));
  const y = (scaleIndex: number, value: number) => {
    const scale = scales[scaleIndex];
    return pad.top + (1 - (value - scale.min) / (scale.max - scale.min)) * (height - pad.top - pad.bottom);
  };

  /** One path per line; gaps (`null`) break it. Long series are thinned to about one point per pixel column. */
  const pathOf = (values: (number | null)[], scaleIndex: number): string => {
    const stride = Math.max(1, Math.floor(values.length / (width * 2)));
    let path = '';
    let open = false;
    for (let index = 0; index < values.length; index += stride) {
      const value = values[index];
      if (typeof value !== 'number' || !Number.isFinite(value)) {
        open = false;
        continue;
      }
      path += `${open ? 'L' : 'M'}${x(index).toFixed(1)},${y(scaleIndex, value).toFixed(1)}`;
      open = true;
    }
    return path;
  };

  const title = block.title ? pickText(block.title, locale) : block.lines.map((line) => pickText(line.label, locale)).join(', ');
  const columns: Column[] = [
    { key: '__x', label: xLabel, kind: 'number', unit: block.x.unit, decimals: 0 },
    ...block.lines.map((line) => ({ key: line.key, label: pickText(line.label, locale), kind: 'number' as const, unit: line.unit })),
  ];
  const rows = asTable
    ? Array.from({ length }, (_unused, index) => {
      const row: Record<string, number | null> = { __x: index };
      for (const line of block.lines) row[line.key] = line.values[index] ?? null;
      return row;
    })
    : [];
  const thresholds = (block.thresholds ?? []).filter((threshold) => drawn(scaleOfLine[threshold.lineKey]));
  // Axis labels: the first scale on the left, the second on the right; further ones only in the legend.
  const axis = (row: 'max' | 'min') => (
    <div className="flex items-baseline justify-between gap-2 text-[10.5px] tabular-nums" data-role={`axis-${row}`}>
      {[0, 1].map((index) => (index < scales.length && drawn(index) ? (
        <span key={index} className={index === 1 ? 'text-right' : ''} style={{ color: colorOfScale(index) }} data-scale={index}>
          {scaleValue(index, scales[index][row])}
        </span>
      ) : <span key={index} />))}
    </div>
  );
  const scaleWord = (index: number) => (index === 0 ? _(AXIS_LEFT) : index === 1 ? _(AXIS_RIGHT) : _(OWN_SCALE));

  return (
    <div className="space-y-1.5" data-testid="plugin-analysis-block-series" data-scales={scales.length}>
      {!asTable && hasValues && (
        <div className="rounded-[var(--radius-sm)] border p-2" style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}>
          {axis('max')}
          <svg
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="none"
            className="block h-28 w-full"
            role="img"
            aria-label={_(curveLabelMessage(title))}
          >
            <line x1={pad.left} x2={width - pad.right} y1={height - pad.bottom} y2={height - pad.bottom} stroke="var(--border-subtle)" strokeWidth={1} vectorEffect="non-scaling-stroke" />
            {thresholds.map((threshold, index) => (
              <line
                key={`t-${index}`}
                data-line-key={threshold.lineKey}
                data-scale={scaleOfLine[threshold.lineKey]}
                x1={pad.left}
                x2={width - pad.right}
                y1={y(scaleOfLine[threshold.lineKey], threshold.value)}
                y2={y(scaleOfLine[threshold.lineKey], threshold.value)}
                stroke={colorOfLine(threshold.lineKey)}
                strokeOpacity={0.9}
                strokeWidth={1}
                strokeDasharray="4 3"
                vectorEffect="non-scaling-stroke"
              />
            ))}
            {block.lines.map((line) => (drawn(scaleOfLine[line.key]) ? (
              <path
                key={line.key}
                data-line-key={line.key}
                data-scale={scaleOfLine[line.key]}
                d={pathOf(line.values, scaleOfLine[line.key])}
                fill="none"
                stroke={colorOfLine(line.key)}
                strokeWidth={1.5}
                strokeLinejoin="round"
                vectorEffect="non-scaling-stroke"
              />
            ) : null))}
          </svg>
          {axis('min')}
          <div className="mt-1 flex flex-wrap items-center justify-between gap-x-3 gap-y-0.5 text-[11px]" style={{ color: 'var(--text-muted)' }}>
            <span className="min-w-0 truncate">{xLabel}: {length > 0 ? _(rangeMessage('0', String(length - 1))) : '–'}</span>
          </div>
          <ul className="mt-1 space-y-0.5 text-[11px]" data-role="series-legend">
            {block.lines.map((line) => {
              const numbers = line.values.filter((value): value is number => typeof value === 'number' && Number.isFinite(value));
              const low = numbers.length > 0 ? Math.min(...numbers) : null;
              const high = numbers.length > 0 ? Math.max(...numbers) : null;
              const scaleIndex = scaleOfLine[line.key];
              return (
                <li key={line.key} className="flex items-baseline gap-1.5" data-line-key={line.key}>
                  <span className="inline-block h-0.5 w-3 shrink-0 translate-y-[-3px] rounded" style={{ background: colorOfLine(line.key) }} aria-hidden />
                  <span className="min-w-0 flex-1" style={{ ...wrapText, color: 'var(--text-strong)' }}>
                    {pickText(line.label, locale)}
                    {several && <span style={{ color: 'var(--text-muted)' }}> · {scaleWord(scaleIndex)}</span>}
                  </span>
                  <span className="shrink-0 tabular-nums" style={{ color: 'var(--text-muted)' }}>
                    {low === null || high === null ? '–' : _(rangeMessage(formatValue(low, 2, line.unit, i18n, _), formatValue(high, 2, line.unit, i18n, _)))}
                  </span>
                </li>
              );
            })}
            {thresholds.map((threshold, index) => {
              const line = block.lines.find((entry) => entry.key === threshold.lineKey)!;
              return (
                <li key={`t-${index}`} className="flex items-center gap-1.5" data-role="threshold">
                  <span className="inline-block w-3 shrink-0 border-t border-dashed" style={{ borderColor: colorOfLine(line.key) }} aria-hidden />
                  <span className="min-w-0 flex-1 truncate" style={{ color: 'var(--text-muted)' }}>
                    {_(thresholdMessage(pickText(line.label, locale), formatValue(threshold.value, 2, line.unit, i18n, _)))}
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      )}
      {asTable && <ValueTable columns={columns} rows={rows} />}
      <Button variant="secondary" size="sm" className="w-full" onClick={() => setAsTable((value) => !value)}>
        {asTable || !hasValues ? _(SHOW_CURVE) : _(SHOW_TABLE)}
      </Button>
    </div>
  );
}

function TextView({ block, locale }: { block: TextBlock; locale: string }) {
  return (
    <div
      className="space-y-1.5 rounded-[var(--radius-sm)] border p-2.5 text-xs leading-relaxed"
      style={{ background: 'var(--surface-1)', borderColor: 'var(--border-subtle)', color: 'var(--text-strong)' }}
    >
      {block.paragraphs.map((paragraph, index) => (
        <p key={index} style={wrapText}>{pickText(paragraph, locale)}</p>
      ))}
    </div>
  );
}

/** All blocks of one result, in order, plus what the host left out. */
export function ResultBlocks({ events, counts }: { events: readonly BlockEvent[]; counts?: { hidden: number; invalid: number } }) {
  const { _, i18n } = useLingui();
  const locale = i18n.locale;
  const blocks = orderedBlocks(events);
  return (
    <div className="space-y-2.5" data-testid="plugin-analysis-blocks">
      {blocks.map(({ block, index }) => {
        let body: React.ReactNode = null;
        switch (block.type) {
          case 'metrics': body = <MetricsView block={block} locale={locale} />; break;
          case 'findings': body = <FindingsView block={block} locale={locale} />; break;
          case 'table': body = <TableView block={block} locale={locale} />; break;
          case 'series': body = <SeriesView block={block} locale={locale} />; break;
          case 'text': body = <TextView block={block} locale={locale} />; break;
          default: return null; // `choices` and later types are not shown here
        }
        return (
          <section key={`${block.id}-${index}`} className="space-y-1" data-block-type={block.type} data-testid={`plugin-analysis-block-${block.id}`}>
            <BlockTitle title={block.title} locale={locale} />
            {body}
          </section>
        );
      })}
      {counts && counts.invalid > 0 && (
        <p className="flex items-start gap-1.5 text-[11px] leading-snug" style={{ color: TONE_COLOR.warning }} data-testid="plugin-analysis-blocks-invalid">
          <AlertTriangle className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden />
          <span>{_(invalidPartsMessage(counts.invalid))}</span>
        </p>
      )}
      {counts && counts.hidden > 0 && (
        <p className="flex items-start gap-1.5 text-[11px] leading-snug" style={{ color: 'var(--text-muted)' }} data-testid="plugin-analysis-blocks-hidden">
          <Info className="mt-px h-3.5 w-3.5 shrink-0" aria-hidden />
          <span>{_(hiddenPartsMessage(counts.hidden))}</span>
        </p>
      )}
    </div>
  );
}
