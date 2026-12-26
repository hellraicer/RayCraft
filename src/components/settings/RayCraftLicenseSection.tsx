// RayCraft: licence, origin and source-code notice for Settings → About (AGPL-3.0 §5/§6, NOTICE.md).
import { useState } from 'react';
import { ExternalLink, FileText, ScrollText } from 'lucide-react';
import { useLingui } from '@lingui/react';
import { msg } from '@lingui/core/macro';

// Dynamic imports live outside components: the React Compiler cannot lower `import()`.
const loadCore = () => import('@tauri-apps/api/core');

export const RAYCRAFT_REPO_URL = 'https://github.com/hellraicer/RayCraft';
export const DRAGONFRUIT_ORIGINAL_URL = 'https://github.com/Open-Resin-Alliance/DragonFruit';
export const DRAGONFRUIT_BASE_VERSION = '0.3.3';
export const THIRD_PARTY_LICENSES_PATH = '/licenses/THIRD_PARTY_LICENSES.txt';

/** Source code of exactly this version: the release tag, or the commit for untagged builds. */
export function sourceCodeUrl(version: string, commit?: string): string {
  const clean = (version ?? '').trim();
  if (clean && clean !== '0.0.0') return `${RAYCRAFT_REPO_URL}/tree/v${clean}`;
  const sha = (commit ?? '').trim();
  return sha ? `${RAYCRAFT_REPO_URL}/tree/${sha}` : RAYCRAFT_REPO_URL;
}

async function openExternal(url: string) {
  try {
    const { invoke } = await loadCore();
    await invoke('open_external_url', { url });
  } catch {
    window.open(url, '_blank');
  }
}

type Props = { version: string; commit?: string };

export function RayCraftLicenseSection({ version, commit }: Props) {
  const { _ } = useLingui();
  const [licensesText, setLicensesText] = useState<string | null>(null);
  const [licensesError, setLicensesError] = useState(false);
  const [showLicenses, setShowLicenses] = useState(false);
  const sourceUrl = sourceCodeUrl(version, commit);

  const toggleLicenses = async () => {
    if (showLicenses) {
      setShowLicenses(false);
      return;
    }
    setShowLicenses(true);
    if (licensesText !== null) return;
    try {
      const response = await fetch(THIRD_PARTY_LICENSES_PATH);
      if (!response.ok) throw new Error(String(response.status));
      setLicensesText(await response.text());
      setLicensesError(false);
    } catch {
      setLicensesError(true);
    }
  };

  const linkStyle = { color: 'var(--accent)', background: 'none', border: 'none', cursor: 'pointer', padding: 0 } as const;

  return (
    <section
      className="rounded-md border p-3 text-[12px]"
      style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-1)', color: 'var(--text-strong)' }}
      aria-label={_(msg`Licence and source code`)}
      data-testid="raycraft-license-section"
    >
      <h5 className="flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wide" style={{ color: 'var(--text-muted)' }}>
        <ScrollText className="h-3.5 w-3.5" aria-hidden="true" />
        {_(msg`Licence and source code`)}
      </h5>
      <ul className="mt-2 space-y-1.5">
        <li>{_(msg`RayCraft is free software under the GNU Affero General Public License v3 (AGPL-3.0).`)}</li>
        <li>
          {_(msg`Based on DragonFruit ${DRAGONFRUIT_BASE_VERSION} by the Open Resin Alliance, modified by Hellraicer. RayCraft is not the original DragonFruit and is not supported by the Open Resin Alliance.`)}{' '}
          <button type="button" onClick={() => void openExternal(DRAGONFRUIT_ORIGINAL_URL)} className="inline-flex items-center gap-0.5 underline underline-offset-2" style={linkStyle}>
            {_(msg`Original project`)}
            <ExternalLink className="h-3 w-3" />
          </button>
        </li>
        <li>
          <button type="button" onClick={() => void openExternal(sourceUrl)} title={sourceUrl} className="inline-flex items-center gap-0.5 underline underline-offset-2" style={linkStyle}>
            {_(msg`Source code of this version`)}
            <ExternalLink className="h-3 w-3" />
          </button>
          <span className="ml-1 font-mono text-[11px]" style={{ color: 'var(--text-muted)' }}>{sourceUrl}</span>
        </li>
        <li>
          <button type="button" onClick={() => void toggleLicenses()} className="inline-flex items-center gap-0.5 underline underline-offset-2" style={linkStyle} aria-expanded={showLicenses}>
            <FileText className="h-3 w-3" aria-hidden="true" />
            {showLicenses ? _(msg`Hide third-party licences`) : _(msg`Show third-party licences`)}
          </button>
          <span className="ml-1" style={{ color: 'var(--text-muted)' }}>
            {_(msg`Rust crates, npm packages, plug-ins; also in the "licenses" folder of the installation.`)}
          </span>
        </li>
      </ul>
      {showLicenses && (
        <pre
          className="mt-2 max-h-72 overflow-auto whitespace-pre-wrap rounded border p-2 font-mono text-[10px] leading-snug custom-scrollbar"
          style={{ borderColor: 'var(--border-subtle)', background: 'var(--surface-0)', color: 'var(--text-strong)' }}
        >
          {licensesError ? _(msg`The licence file could not be loaded.`) : licensesText ?? _(msg`Loading…`)}
        </pre>
      )}
    </section>
  );
}
