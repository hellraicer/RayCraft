'use client';

import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Check,
  ChevronDown,
  ClipboardCopy,
  ExternalLink,
  FileWarning,
  Filter,
  FolderOpen,
  Info,
  Pause,
  Play,
  RefreshCcw,
  ScrollText,
  Trash2,
} from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { useLingui } from '@lingui/react';
import { msg, plural } from '@lingui/core/macro';
import type { MessageDescriptor } from '@lingui/core';
import { Trans } from '@lingui/react/macro';
import { Spinner } from '@/components/atoms';
import { attemptAsync, withCleanupAsync } from '@/utils/compilerControlFlow';
import { describeGpu } from '@/utils/debug/startupHeader';

// ── Types ─────────────────────────────────────────────────────────────────────

export type LogLevelFilter = 'error' | 'warn' | 'info' | 'debug' | 'trace';

type ParsedLogLine = {
  raw: string;
  level: LogLevelFilter | 'unknown';
  timestamp: string;
  target: string;
  message: string;
};

type Translate = (descriptor: MessageDescriptor, values?: Record<string, unknown>) => string;

// ── Storage keys ──────────────────────────────────────────────────────────────

const LOG_LEVEL_STORAGE_KEY = 'dragonfruit-logging:min-level';
const DEFAULT_LOG_LEVEL: LogLevelFilter = 'info';

// ── Helpers ───────────────────────────────────────────────────────────────────

const isTauri =
  typeof window !== 'undefined' &&
  '__TAURI_INTERNALS__' in window;

export function getSavedLogLevel(): LogLevelFilter {
  if (typeof window === 'undefined') return DEFAULT_LOG_LEVEL;
  const saved = window.localStorage.getItem(LOG_LEVEL_STORAGE_KEY);
  const valid: LogLevelFilter[] = ['error', 'warn', 'info', 'debug', 'trace'];
  return valid.includes(saved as LogLevelFilter) ? (saved as LogLevelFilter) : DEFAULT_LOG_LEVEL;
}

export function saveLogLevel(level: LogLevelFilter) {
  if (typeof window === 'undefined') return;
  window.localStorage.setItem(LOG_LEVEL_STORAGE_KEY, level);
  // Persist to disk so Rust reads the correct level on next startup.
  if (isTauri) {
    invoke('set_log_level_pref', { level }).catch(() => {});
  }
}

/** The log folder as Rust resolves it, so a portable copy shows its own folder. */
async function resolveLogFilePath(): Promise<string> {
  return invoke<string>('log_file_path');
}

async function revealLogFile(path: string): Promise<void> {
  await invoke('reveal_in_file_manager', { path });
}

async function openLogFile(): Promise<void> {
  await invoke('open_log_file');
}

async function deleteLogFile(): Promise<void> {
  await invoke('delete_log_file');
}

function todayStamp(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/**
 * Asks for a file name, then lets Rust write the redacted report there.
 * Returns the saved file name, or null when the dialog was cancelled.
 */
async function createBugReport(translate: Translate): Promise<string | null> {
  let path: string;
  try {
    path = await invoke<string>('pick_save_path', {
      args: {
        defaultFilename: `${translate(msg({ message: 'RayCraft-bug-report', comment: 'File name of the saved bug report, without date and extension. Use only letters, digits and hyphens.' }))}-${todayStamp()}.txt`,
        filters: [{ name: translate(msg`Text file`), extensions: ['txt'] }],
      },
    });
  } catch (err) {
    if (String(err).toLowerCase().includes('cancelled')) return null;
    throw err;
  }
  return invoke<string>('create_bug_report', { path, gpu: describeGpu() });
}

/** A module-scope helper because it interpolates: React Compiler renames inline `msg` locals in production. */
function formatLineCount(translate: Translate, visible: number, filtered: number): string {
  if (filtered > 0) {
    return translate(msg`${plural(visible, { one: '# line', other: '# lines' })} (${filtered} filtered)`);
  }
  return translate(msg`${plural(visible, { one: '# line', other: '# lines' })}`);
}

// ── Log line parser ───────────────────────────────────────────────────────────

const LEVEL_PATTERN = /\b(ERROR|WARN(?:ING)?|INFO|DEBUG|TRACE)\b/i;

// RayCraft format: [YYYY-MM-DD][HH:MM:SS][LEVEL][target] message (older lines: target before level)
const BRACKET_RE = /^\[(\d{4}-\d{2}-\d{2})\]\[(\d{2}:\d{2}:\d{2})\]\[([^\]]+)\]\[([^\]]*)\]\s*(.*)/;
// ISO-style: 2024-01-01T12:00:00.000Z LEVEL [target] message
const ISO_RE = /^(\d{4}-\d{2}-\d{2}T[\d:.]+Z?)\s+(\w+)\s+\[([^\]]*)\]\s*(.*)/;

function normalizeLevel(raw: string): LogLevelFilter | 'unknown' {
  const l = raw.toUpperCase();
  if (l === 'ERROR') return 'error';
  if (l === 'WARN' || l === 'WARNING') return 'warn';
  if (l === 'INFO') return 'info';
  if (l === 'DEBUG') return 'debug';
  if (l === 'TRACE') return 'trace';
  return 'unknown';
}

export function parseLogLine(raw: string): ParsedLogLine {
  let m = BRACKET_RE.exec(raw);
  if (m) {
    const levelFirst = normalizeLevel(m[3]) !== 'unknown';
    return {
      raw,
      level: normalizeLevel(levelFirst ? m[3] : m[4]),
      timestamp: `${m[1]} ${m[2]}`,
      target: levelFirst ? m[4] : m[3],
      message: m[5],
    };
  }
  m = ISO_RE.exec(raw);
  if (m) {
    return { raw, level: normalizeLevel(m[2]), timestamp: m[1], target: m[3], message: m[4] };
  }
  // Fallback: scan for a level keyword anywhere in the line
  const lm = LEVEL_PATTERN.exec(raw);
  return { raw, level: lm ? normalizeLevel(lm[1]) : 'unknown', timestamp: '', target: '', message: raw };
}

// Rank: lower number = more severe. error=0 … trace=4, unknown=5
const LEVEL_RANK: Record<LogLevelFilter | 'unknown', number> = {
  error: 0,
  warn: 1,
  info: 2,
  debug: 3,
  trace: 4,
  unknown: 5,
};

// ── Level styling ─────────────────────────────────────────────────────────────

const LEVEL_META: Record<LogLevelFilter | 'unknown', { label: MessageDescriptor | null; color: string; description: MessageDescriptor | null }> = {
  error: {
    label: msg({ message: 'Error', context: 'Log level' }),
    color: '#f87171',
    description: msg`Only critical failures`,
  },
  warn: {
    label: msg({ message: 'Warn', context: 'Log level' }),
    color: '#fb923c',
    description: msg`Warnings and errors`,
  },
  info: {
    label: msg({ message: 'Info', context: 'Log level' }),
    color: '#4ade80',
    description: msg`Normal operational messages (recommended)`,
  },
  debug: {
    label: msg({ message: 'Debug', context: 'Log level' }),
    color: '#60a5fa',
    description: msg`Verbose internal state`,
  },
  trace: {
    label: msg({ message: 'Trace', context: 'Log level' }),
    color: '#a78bfa',
    description: msg`Maximum verbosity — may impact performance`,
  },
  unknown: { label: null, color: '#6b7280', description: null },
};

const LEVEL_OPTIONS: LogLevelFilter[] = ['error', 'warn', 'info', 'debug', 'trace'];

// 2 s poll, cap at 2000 lines from file tail
const POLL_INTERVAL_MS = 2000;
const MAX_LINES = 2000;

// ── Noise filter ──────────────────────────────────────────────────────────────
// These are chatty low-level crates we never need to see even at Debug level.
const NOISE_TARGETS = new Set([
  'tungstenite::client',
  'tungstenite::handshake::client',
  'tungstenite::handshake::server',
  'reqwest::connect',
  'reqwest::async_impl::client',
  'hyper::client',
  'hyper_util::client',
  'rustls',
  'h2',
]);

function isNoiseLine(line: ParsedLogLine): boolean {
  if (!line.target) return false;
  return NOISE_TARGETS.has(line.target);
}

// ── Component ──────────────────────────────────────────────────────────────────

type LoggingSettingsTabProps = {
  logLevel: LogLevelFilter;
  onLogLevelChange: (level: LogLevelFilter) => void;
};

export function LoggingSettingsTab({ logLevel, onLogLevelChange }: LoggingSettingsTabProps) {
  const { _ } = useLingui();
  const [logPath, setLogPath] = useState<string | null>(null);
  const [logPathError, setLogPathError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState<string | null>(null);
  const [revealing, setRevealing] = useState(false);
  const [revealError, setRevealError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [reporting, setReporting] = useState(false);
  const [reportSaved, setReportSaved] = useState<string | null>(null);
  const [reportError, setReportError] = useState<string | null>(null);

  // Live viewer
  const [lines, setLines] = useState<ParsedLogLine[]>([]);
  const [viewerFilter, setViewerFilter] = useState<LogLevelFilter>('trace');
  const [hideNoise, setHideNoise] = useState(true);
  const [isLive, setIsLive] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const autoScrollRef = useRef(true);

  useEffect(() => {
    if (!isTauri) return;
    resolveLogFilePath().then(setLogPath).catch((err) => setLogPathError(String(err)));
  }, []);

  // ── Polling ────────────────────────────────────────────────────────────────

  const fetchLines = useCallback(async () => {
    if (!isTauri) return;
    try {
      const raw: string = await invoke('read_log_tail', { lines: MAX_LINES });
      if (!raw) { setLines([]); return; }
      setLines(raw.split('\n').filter(Boolean).map(parseLogLine));
      setLoadError(null);
    } catch (err) {
      setLoadError(String(err));
    }
  }, []);

  useEffect(() => {
    if (!isLive) return;
    fetchLines();
    const id = setInterval(fetchLines, POLL_INTERVAL_MS);
    return () => clearInterval(id);
  }, [isLive, fetchLines]);

  // ── Auto-scroll ────────────────────────────────────────────────────────────

  useEffect(() => {
    if (autoScrollRef.current && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [lines]);

  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    autoScrollRef.current = atBottom;
  }, []);

  // ── Actions ────────────────────────────────────────────────────────────────

  const handleCopy = useCallback(async () => {
    if (!logPath) return;
    try { await navigator.clipboard.writeText(logPath); setCopied(true); setTimeout(() => setCopied(false), 2000); }
    catch { /* clipboard unavailable */ }
  }, [logPath]);

  const handleReveal = useCallback(async () => {
    if (!logPath || !isTauri) return;
    setRevealing(true); setRevealError(null);
    await withCleanupAsync(async () => {
      const attempted = await attemptAsync(async () => { await revealLogFile(logPath); });
      if (!attempted.ok) {
        const err = attempted.error; setRevealError(String(err)); }
    }, () => { setRevealing(false); });
  }, [logPath]);

  const handleOpen = useCallback(async () => {
    if (!isTauri) return;
    setOpening(true); setOpenError(null);
    await withCleanupAsync(async () => {
      const attempted = await attemptAsync(async () => { await openLogFile(); });
      if (!attempted.ok) {
        const err = attempted.error; setOpenError(String(err)); }
    }, () => { setOpening(false); });
  }, []);

  const handleDelete = useCallback(async () => {
    if (!isTauri) return;
    setDeleting(true); setDeleteError(null);
    await withCleanupAsync(async () => {
      const attempted = await attemptAsync(async () => {
        await deleteLogFile();
        setLines([]);
      });
      if (!attempted.ok) {
        const err = attempted.error; setDeleteError(String(err)); }
    }, () => { setDeleting(false); });
  }, []);

  const handleReport = useCallback(async () => {
    if (!isTauri) return;
    setReporting(true); setReportError(null); setReportSaved(null);
    await withCleanupAsync(async () => {
      const attempted = await attemptAsync(async () => {
        const saved = await createBugReport(_);
        if (saved !== null) setReportSaved(saved);
      });
      if (!attempted.ok) {
        const err = attempted.error; setReportError(String(err)); }
    }, () => { setReporting(false); });
  }, [_]);

  const handleClearViewer = useCallback(() => setLines([]), []);

  // ── Filtered view ──────────────────────────────────────────────────────────

  const visibleLines = lines.filter(
    (l) => LEVEL_RANK[viewerFilter] >= LEVEL_RANK[l.level] && !(hideNoise && isNoiseLine(l)),
  );

  const { color: filterColor, label: filterLabel } = LEVEL_META[viewerFilter];

  // ── Render ─────────────────────────────────────────────────────────────────

  return (
    <div className="flex flex-col gap-3.5">

      {/* Log file location */}
      <section
        className="rounded-xl border p-4"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        <div className="flex items-start gap-2 mb-3">
          <span
            className="inline-flex h-8 w-8 items-center justify-center rounded-md border shrink-0"
            style={{ borderColor: 'var(--border-subtle)', background: 'color-mix(in srgb, var(--surface-2), transparent 8%)' }}
          >
            <ScrollText className="h-4 w-4 flex-shrink-0" style={{ color: 'var(--accent)' }} />
          </span>
          <div className="flex-1">
            <h3 className="text-xs font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Log File</Trans></h3>
            <p className="text-xs mt-0.5" style={{ color: 'var(--text-muted)' }}>
              <Trans>
                RayCraft writes its log to this file. RayCraft keeps the current file and up to three older
                ones of 5 MB each. To report a problem, create a bug report below instead of sharing the log directly.
              </Trans>
            </p>
          </div>
        </div>

        <div
          className="rounded-lg border flex items-stretch overflow-hidden"
          style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
        >
          <div className="flex-1 px-3 py-2.5 min-w-0">
            {!isTauri ? (
              <span className="text-xs" style={{ color: 'var(--text-muted)' }}><Trans>Only available in the desktop app.</Trans></span>
            ) : logPathError ? (
              <span className="text-xs" style={{ color: '#f87171' }}>{logPathError}</span>
            ) : logPath === null ? (
              <span className="flex items-center gap-1.5 text-xs" style={{ color: 'var(--text-muted)' }}>
                <Spinner size="xs" /><Trans>Resolving path…</Trans>
              </span>
            ) : (
              <span className="block text-xs font-mono truncate select-all" style={{ color: 'var(--text-strong)' }} title={logPath}>
                {logPath}
              </span>
            )}
          </div>

          <div className="flex border-l" style={{ borderColor: 'var(--border-subtle)' }}>
            <button type="button" onClick={handleCopy} disabled={!logPath} title={_(msg`Copy path`)} aria-label={_(msg`Copy path`)}
              className="inline-flex items-center justify-center px-3 transition-colors duration-150"
              style={{ color: copied ? 'var(--accent)' : 'var(--text-muted)' }}>
              {copied ? <Check className="h-3.5 w-3.5" /> : <ClipboardCopy className="h-3.5 w-3.5" />}
            </button>
            {isTauri && (
              <>
                <button type="button" onClick={handleOpen} disabled={!logPath || opening} title={_(msg`Open in text editor`)} aria-label={_(msg`Open in text editor`)}
                  className="inline-flex items-center justify-center px-3 border-l transition-colors duration-150"
                  style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-muted)' }}>
                  {opening ? <Spinner size="sm" /> : <ExternalLink className="h-3.5 w-3.5" />}
                </button>
                <button type="button" onClick={handleReveal} disabled={!logPath || revealing} title={_(msg`Reveal in file manager`)} aria-label={_(msg`Reveal in file manager`)}
                  className="inline-flex items-center justify-center px-3 border-l transition-colors duration-150"
                  style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-muted)' }}>
                  {revealing ? <Spinner size="sm" /> : <FolderOpen className="h-3.5 w-3.5" />}
                </button>
                <button type="button" onClick={handleDelete} disabled={deleting} title={_(msg`Delete the log and its older files`)} aria-label={_(msg`Delete the log and its older files`)}
                  className="inline-flex items-center justify-center px-3 border-l transition-colors duration-150"
                  style={{ borderColor: 'var(--border-subtle)', color: deleting ? 'var(--text-muted)' : '#f87171' }}>
                  {deleting ? <Spinner size="sm" /> : <Trash2 className="h-3.5 w-3.5" />}
                </button>
              </>
            )}
          </div>
        </div>

        {revealError && (
          <p className="mt-2 text-xs" style={{ color: '#f87171' }}>{revealError}</p>
        )}
        {openError && (
          <p className="mt-2 text-xs" style={{ color: '#f87171' }}>{openError}</p>
        )}
        {deleteError && (
          <p className="mt-2 text-xs" style={{ color: '#f87171' }}>{deleteError}</p>
        )}
      </section>

      {/* Bug report */}
      <section
        className="rounded-xl border p-4"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        <div className="flex items-start gap-2 mb-3">
          <span
            className="inline-flex h-8 w-8 items-center justify-center rounded-md border shrink-0"
            style={{ borderColor: 'var(--border-subtle)', background: 'color-mix(in srgb, var(--surface-2), transparent 8%)' }}
          >
            <FileWarning className="h-4 w-4 flex-shrink-0" style={{ color: 'var(--accent)' }} />
          </span>
          <div className="flex-1">
            <h3 className="text-xs font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Bug report</Trans></h3>
            <p className="text-xs mt-0.5" style={{ color: 'var(--text-muted)' }}>
              <Trans>
                Saves a text file with the RayCraft version, the operating system version, the processor architecture, the
                graphics card and the last 500 log lines. User names, paths, model file names, IP addresses and tokens
                are replaced by placeholders. The file is only saved on this computer; nothing is sent.
              </Trans>
            </p>
            <p className="text-xs mt-1" style={{ color: 'var(--text-muted)' }}>
              <Trans>Please read the file before you share it.</Trans>
            </p>
          </div>
        </div>
        <button
          type="button"
          onClick={handleReport}
          disabled={!isTauri || reporting}
          className="inline-flex items-center gap-1.5 rounded-md border px-3 py-1.5 text-xs font-semibold transition-colors duration-150"
          style={{ borderColor: 'color-mix(in srgb, var(--accent), var(--border-subtle) 50%)', color: 'var(--text-strong)', background: 'var(--surface-2)' }}
        >
          {reporting ? <Spinner size="xs" /> : <FileWarning className="h-3.5 w-3.5" />}
          <Trans>Create bug report…</Trans>
        </button>
        {reportSaved && (
          <p className="mt-2 text-xs" style={{ color: 'var(--text-muted)' }}>
            <Trans>Bug report saved:</Trans>{' '}
            <span className="font-mono" style={{ color: 'var(--text-strong)' }}>{reportSaved}</span>
          </p>
        )}
        {reportError && (
          <p className="mt-2 text-xs" style={{ color: '#f87171' }}>
            <Trans>The bug report could not be saved.</Trans>{' '}
            <span className="font-mono">{reportError}</span>
          </p>
        )}
      </section>

      {/* Log level */}
      <section
        className="rounded-xl border p-4"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        <div className="flex items-start gap-2 mb-3">
          <span
            className="inline-flex h-8 w-8 items-center justify-center rounded-md border shrink-0"
            style={{ borderColor: 'var(--border-subtle)', background: 'color-mix(in srgb, var(--surface-2), transparent 8%)' }}
          >
            <Filter className="h-4 w-4 flex-shrink-0" style={{ color: 'var(--accent)' }} />
          </span>
          <div className="flex-1">
            <h3 className="text-xs font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Minimum Log Level</Trans></h3>
            <p className="text-xs mt-0.5" style={{ color: 'var(--text-muted)' }}>
              <Trans>Controls the least-significant event written to the log file. Changes apply immediately and persist across restarts.</Trans>
            </p>
          </div>
        </div>

        <div className="flex flex-col gap-1.5">
          {LEVEL_OPTIONS.map((value) => {
            const { label, description, color } = LEVEL_META[value];
            const active = logLevel === value;
            return (
              <button key={value} type="button" onClick={() => onLogLevelChange(value)}
                className="flex items-center gap-3 rounded-lg border px-3 py-2 text-left transition-all duration-150"
                style={active
                  ? {
                    borderColor: `color-mix(in srgb, ${color}, var(--border-subtle) 40%)`,
                    background: `color-mix(in srgb, ${color}, var(--surface-0) 90%)`,
                    boxShadow: `0 0 0 1px color-mix(in srgb, ${color}, transparent 78%) inset`,
                  }
                  : { borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
              >
                <span className="inline-flex h-2 w-2 rounded-full flex-shrink-0"
                  style={{ background: color, boxShadow: active ? `0 0 6px ${color}` : 'none' }} />
                <span className="min-w-0 flex-1">
                  <span className="block text-[12px] font-semibold" style={{ color: 'var(--text-strong)' }}>{label ? _(label) : null}</span>
                  <span className="block text-xs" style={{ color: 'var(--text-muted)' }}>{description ? _(description) : null}</span>
                </span>
                {active && <Check className="h-3.5 w-3.5 flex-shrink-0" style={{ color }} />}
              </button>
            );
          })}
        </div>
      </section>

      {/* Live log viewer */}
      <section
        className="rounded-xl border overflow-hidden"
        style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' }}
      >
        {/* Toolbar */}
        <div
          className="flex items-center gap-2 px-3 py-2 border-b"
          style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
        >
          {/* Live indicator */}
          <span className="flex items-center gap-1.5 flex-1 min-w-0">
            <span
              className="inline-block h-1.5 w-1.5 rounded-full flex-shrink-0"
              style={{
                background: isLive ? '#4ade80' : '#6b7280',
                boxShadow: isLive ? '0 0 5px #4ade80' : 'none',
              }}
            />
            <span className="text-xs font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Live Log</Trans></span>
            <span className="text-[11px]" style={{ color: 'var(--text-muted)' }}>
              {formatLineCount(_, visibleLines.length, lines.length - visibleLines.length)}
            </span>
          </span>

          {/* Noise filter toggle */}
          <button
            type="button"
            onClick={() => setHideNoise((v) => !v)}
            title={hideNoise ? _(msg`Show low-level transport noise (tungstenite, reqwest…)`) : _(msg`Hide transport noise`)}
            className="inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-[11px] transition-colors duration-150"
            style={{
              borderColor: 'var(--border-subtle)',
              color: hideNoise ? 'var(--text-muted)' : '#fb923c',
              background: hideNoise ? 'transparent' : 'color-mix(in srgb, #fb923c, var(--surface-0) 88%)',
            }}
          >
            {hideNoise ? <Trans>noise hidden</Trans> : <Trans>noise shown</Trans>}
          </button>

          {/* Filter dropdown */}
          <div className="relative">
            <button
              type="button"
              onClick={() => setFilterOpen((o) => !o)}
              className="inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs transition-colors duration-150"
              style={{
                borderColor: `color-mix(in srgb, ${filterColor}, var(--border-subtle) 50%)`,
                background: `color-mix(in srgb, ${filterColor}, var(--surface-0) 88%)`,
                color: 'var(--text-strong)',
              }}
            >
              <span className="h-1.5 w-1.5 rounded-full flex-shrink-0" style={{ background: filterColor }} />
              {filterLabel ? _(filterLabel) : null}
              <ChevronDown className="h-3 w-3 opacity-60" />
            </button>
            {filterOpen && (
              <div
                className="absolute right-0 top-full mt-1 z-20 rounded-lg border shadow-lg overflow-hidden min-w-[100px]"
                style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-2)' }}
              >
                {LEVEL_OPTIONS.map((v) => {
                  const { label, color } = LEVEL_META[v];
                  const active = viewerFilter === v;
                  return (
                    <button
                      key={v}
                      type="button"
                      onClick={() => { setViewerFilter(v); setFilterOpen(false); }}
                      className="flex items-center gap-2 w-full px-3 py-1.5 text-xs text-left transition-colors duration-100"
                      style={{
                        color: 'var(--text-strong)',
                        background: active ? `color-mix(in srgb, ${color}, var(--surface-0) 85%)` : 'transparent',
                      }}
                    >
                      <span className="h-1.5 w-1.5 rounded-full flex-shrink-0" style={{ background: color }} />
                      {label ? _(label) : null}
                      {active && <Check className="ml-auto h-3 w-3" style={{ color }} />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {/* Live toggle */}
          <button
            type="button"
            onClick={() => setIsLive((l) => !l)}
            title={isLive ? _(msg`Pause polling`) : _(msg`Resume polling`)}
            aria-label={isLive ? _(msg`Pause polling`) : _(msg`Resume polling`)}
            className="inline-flex items-center justify-center rounded-md border px-2 py-1 transition-colors duration-150"
            style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-muted)' }}
          >
            {isLive ? <Pause className="h-3 w-3" /> : <Play className="h-3 w-3" />}
          </button>

          {/* Manual refresh */}
          {!isLive && (
            <button
              type="button"
              onClick={fetchLines}
              title={_(msg`Refresh now`)}
              aria-label={_(msg`Refresh now`)}
              className="inline-flex items-center justify-center rounded-md border px-2 py-1 transition-colors duration-150"
              style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-muted)' }}
            >
              <RefreshCcw className="h-3 w-3" />
            </button>
          )}

          {/* Clear */}
          <button
            type="button"
            onClick={handleClearViewer}
            title={_(msg`Clear viewer`)}
            aria-label={_(msg`Clear viewer`)}
            className="inline-flex items-center justify-center rounded-md border px-2 py-1 transition-colors duration-150"
            style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-muted)' }}
          >
            <Trash2 className="h-3 w-3" />
          </button>
        </div>

        {/* Log output */}
        <div
          ref={scrollRef}
          onScroll={handleScroll}
          className="overflow-y-auto font-mono text-xs leading-snug"
          style={{
            height: 320,
            background: 'var(--surface-0, #0e0e0e)',
            padding: '8px 12px',
          }}
        >
          {loadError ? (
            <span style={{ color: '#f87171' }}>{loadError}</span>
          ) : !isTauri ? (
            <span style={{ color: '#6b7280' }}><Trans>Log viewer only available in the desktop build.</Trans></span>
          ) : visibleLines.length === 0 ? (
            <span style={{ color: '#4b5563' }}>
              {lines.length === 0 ? <Trans>No log entries yet.</Trans> : <Trans>All lines filtered out.</Trans>}
            </span>
          ) : (
            visibleLines.map((line, i) => (
              <LogLineRow key={i} line={line} />
            ))
          )}
        </div>
      </section>

      {/* Info callout */}
      <div
        className="rounded-lg border px-3 py-2.5 flex items-start gap-2.5"
        style={{
          borderColor: 'color-mix(in srgb, var(--accent), var(--border-subtle) 60%)',
          background: 'color-mix(in srgb, var(--accent), var(--surface-0) 94%)',
        }}
      >
        <Info className="h-3.5 w-3.5 mt-0.5 flex-shrink-0" style={{ color: 'var(--accent)' }} />
        <p className="text-xs leading-snug" style={{ color: 'var(--text-muted)' }}>
          <Trans>
            The minimum log level applies <strong style={{ color: 'var(--text-strong)' }}>immediately</strong> and is
            also saved for next launch. The viewer filter and noise suppression are local-only — they do not affect what is written to disk.
          </Trans>
        </p>
      </div>
    </div>
  );
}

// ── LogLineRow ─────────────────────────────────────────────────────────────────

function LogLineRow({ line }: { line: ParsedLogLine }) {
  const { color } = LEVEL_META[line.level];
  // i18n-ignore — raw level keyword as written in the log file
  const levelLabel = line.level === 'unknown' ? '?' : line.level.toUpperCase().padEnd(5);

  return (
    <div className="flex gap-2 min-w-0 hover:bg-white/[0.03] rounded px-0.5 -mx-0.5">
      <span
        className="flex-shrink-0 text-[11px] font-bold tracking-wide pt-px"
        style={{ color, minWidth: 38, userSelect: 'none' }}
      >
        {levelLabel}
      </span>
      {line.timestamp && (
        <span className="flex-shrink-0 text-[11px] pt-px" style={{ color: '#4b5563', userSelect: 'none' }}>
          {line.timestamp}
        </span>
      )}
      {line.target && (
        <span className="flex-shrink-0 text-[11px] pt-px truncate max-w-[140px]" style={{ color: '#6b7280' }}>
          {line.target}
        </span>
      )}
      <span className="flex-1 min-w-0 break-all" style={{ color: line.level === 'error' ? 'var(--danger)' : line.level === 'warn' ? 'color-mix(in srgb, #f59e0b, var(--text-strong) 20%)' : 'var(--text-strong)' }}>
        {line.message || line.raw}
      </span>
    </div>
  );
}
