'use client';

/**
 * Settings → "MCP and API": a short explanation and the entry for Claude Desktop with this
 * installation's paths, to copy by hand. Starts nothing and writes no client configuration.
 */
import React from 'react';
import { Trans } from '@lingui/react/macro';
import { invoke } from '@tauri-apps/api/core';
import { Check, ClipboardCopy } from 'lucide-react';
import { claudeDesktopEntry, type HeadlessInfo } from '@/features/headless/claudeDesktopEntry';

function PathRow({ label, value }: { label: React.ReactNode; value: string }) {
  return (
    <div className="text-xs">
      <span style={{ color: 'var(--text-muted)' }}>{label}</span>
      <span className="block font-mono break-all select-all" style={{ color: 'var(--text-strong)' }}>{value}</span>
    </div>
  );
}

export function McpApiSettingsTab() {
  const [info, setInfo] = React.useState<HeadlessInfo | null>(null);
  const [failed, setFailed] = React.useState(false);
  const [copied, setCopied] = React.useState(false);

  React.useEffect(() => {
    let alive = true;
    invoke<HeadlessInfo>('headless_info_command')
      .then((value) => { if (alive) setInfo(value); })
      .catch(() => { if (alive) setFailed(true); });
    return () => { alive = false; };
  }, []);

  const entry = info ? claudeDesktopEntry(info) : '';
  const overrides = info?.envOverrides?.join(', ') ?? '';
  const copy = React.useCallback(() => {
    if (!entry) return;
    void navigator.clipboard.writeText(entry).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    }).catch(() => {});
  }, [entry]);

  const card = 'rounded-lg border p-3 space-y-2';
  const cardStyle = { borderColor: 'var(--border-subtle)', background: 'var(--surface-1)' };

  return (
    <div className="flex flex-col space-y-3">
      <section className={card} style={cardStyle}>
        <p className="text-xs" style={{ color: 'var(--text-strong)' }}>
          <Trans>RayCraft can check, repair, hollow and slice models without a window: through an MCP server for AI clients such as Claude Desktop, or through a local HTTP API. Neither can send anything to a printer.</Trans>
        </p>
        <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
          <Trans>Nothing starts by itself, neither with Windows nor with RayCraft. The MCP server is started by the client that uses it. The HTTP API is off; it runs only when you start it, then only on 127.0.0.1 and with a token.</Trans>
        </p>
      </section>

      {failed || (info && !info.available) ? (
        <section className={card} style={cardStyle}>
          <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
            <Trans>This copy of RayCraft has no MCP/API part (for example a development build). The Windows installer includes it.</Trans>
          </p>
        </section>
      ) : null}

      {info && info.available ? (
        <>
          <section className={card} style={cardStyle}>
            <h3 className="text-sm font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Claude Desktop</Trans></h3>
            <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
              <Trans>Add this entry under "mcpServers" in Claude Desktop's configuration file (in Claude Desktop: Settings → Developer → Edit Config), save it and restart Claude Desktop. RayCraft does not change that file.</Trans>
            </p>
            <div className="relative">
              <pre
                className="text-xs font-mono rounded-md border p-2 overflow-x-auto select-all"
                style={{ borderColor: 'var(--border-subtle)', color: 'var(--text-strong)' }}
              >{entry}</pre>
              <button
                type="button"
                onClick={copy}
                className="absolute top-1.5 right-1.5 inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs"
                style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-2)', color: 'var(--text-strong)' }}
              >
                {copied ? <Check className="h-3.5 w-3.5" /> : <ClipboardCopy className="h-3.5 w-3.5" />}
                {copied ? <Trans>Copied</Trans> : <Trans>Copy</Trans>}
              </button>
            </div>
            <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
              <Trans>If the file already has other servers, add only the "raycraft" part inside the existing "mcpServers".</Trans>
            </p>
          </section>

          <section className={card} style={cardStyle}>
            <h3 className="text-sm font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>Folders</Trans></h3>
            <PathRow label={<Trans>The tools read and write only in this folder (put models here):</Trans>} value={info.workDir} />
            <PathRow label={<Trans>Program files of this installation:</Trans>} value={info.headlessDir} />
            {overrides ? (
              <p className="text-xs" style={{ color: 'var(--text-strong)' }}>
                <Trans>Changed by environment variables of RayCraft: {overrides}</Trans>
              </p>
            ) : null}
            <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
              <Trans>These are the folders without extra settings. Variables such as RAYCRAFT_HEADLESS_DATA, RAYCRAFT_HEADLESS_ROOTS or RAYCRAFT_API_TOKEN_FILE in the "env" part of the client's entry replace them; RayCraft cannot see those.</Trans>
            </p>
          </section>

          <section className={card} style={cardStyle}>
            <h3 className="text-sm font-semibold" style={{ color: 'var(--text-strong)' }}><Trans>HTTP API (off by default)</Trans></h3>
            <PathRow label={<Trans>Start by hand (ends when the window is closed):</Trans>} value={info.apiStarter} />
            <PathRow label={<Trans>Token file: created with a random token at the first start and kept after that; at every start it is written anew so that only you can read it:</Trans>} value={info.tokenFile} />
            <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
              <Trans>A new token: delete the file; the next start creates one. RAYCRAFT_API_TOKEN (at least 32 characters) replaces the file.</Trans>
            </p>
          </section>
        </>
      ) : null}
    </div>
  );
}
