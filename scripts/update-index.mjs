// Updates the project page (index.html, served by GitHub Pages from main) from one
// source: the published GitHub release (tag, link, date, installer name, size,
// SHA-256 and the release notes). README.md must name the same version.
//
// Every place it fills is checked; if one is missing or the release lacks data,
// the script stops with an error instead of leaving part of the page stale.
//
// Usage:
//   node scripts/update-index.mjs --release-json release.json [--readme README.md]
//        [--index index.html] [--out index.html]
//   node scripts/update-index.mjs --print-readme-version [--readme README.md]
//
// release.json is the GitHub API object of one release
// (`gh api repos/<owner>/<repo>/releases/tags/<tag>`).
//
// Release notes: `## English` first, `## Deutsch` below (see AGENTS.md); the
// bullet points ("- ...") of each section become the "New in" card.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const VERSION_RE = '\\d+\\.\\d+\\.\\d+(?:-[0-9A-Za-z.]+)?';
// Places that show the current version via <span class='rc-version'>:
// beta notice, feature intro and footer, each in the HTML and in both translations.
const EXPECTED_VERSION_SPANS = 9;

class UpdateError extends Error {}
const fail = (msg) => {
  throw new UpdateError(msg);
};

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith('--')) fail(`Unknown argument: ${a}`);
    const key = a.slice(2);
    if (key === 'print-readme-version') args[key] = true;
    else {
      const v = argv[++i];
      if (v === undefined) fail(`Missing value for --${key}`);
      args[key] = v;
    }
  }
  return args;
}

export function readmeVersion(readme) {
  const m =
    readme.match(new RegExp(`\\*\\*Beta:\\*\\*\\s*version\\s+\`v?(${VERSION_RE})\``, 'i')) ||
    readme.match(new RegExp(`\\bversion\\s+\`v?(${VERSION_RE})\``, 'i'));
  if (!m) fail('No RayCraft version found in README.md.');
  return m[1];
}

export function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

// Small, safe Markdown subset: `code`, **bold**, *em*, [text](https://...).
// Everything is escaped first; only these tags are produced.
export function inlineMarkdown(text) {
  return String(text)
    .split('`')
    .map((part, i) => {
      const esc = escapeHtml(part);
      if (i % 2 === 1) return `<code>${esc}</code>`;
      return esc
        .replace(/\[([^\]]+)\]\((https:\/\/[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>')
        .replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
        .replace(/\*([^*\s][^*]*?)\*/g, '<em>$1</em>');
    })
    .join('');
}

export function notesSections(body) {
  const text = String(body ?? '').replace(/\r\n?/g, '\n');
  const sections = {};
  const order = [];
  let current = null;
  for (const line of text.split('\n')) {
    const h = line.match(/^##\s+(English|Deutsch)\s*$/);
    if (h) {
      current = h[1] === 'English' ? 'en' : 'de';
      order.push(current);
      sections[current] = [];
      continue;
    }
    if (/^#{1,2}\s/.test(line)) {
      current = null;
      continue;
    }
    if (!current) continue;
    const bullet = line.match(/^[-*]\s+(.*)$/);
    if (bullet) sections[current].push(bullet[1].trim());
    else if (/^\s+\S/.test(line) && sections[current].length > 0) {
      sections[current][sections[current].length - 1] += ` ${line.trim()}`;
    }
  }
  for (const lang of ['en', 'de']) {
    const name = lang === 'en' ? 'English' : 'Deutsch';
    if (!sections[lang]) fail(`Release notes have no "## ${name}" section.`);
    if (sections[lang].length === 0) fail(`Release notes section "## ${name}" has no bullet points.`);
  }
  const warnings = [];
  if (order[0] !== 'en') warnings.push('Release notes: "## English" should come first, "## Deutsch" below.');
  return { sections, warnings };
}

export function releaseFacts(release, version) {
  if (!release || typeof release !== 'object') fail('Release JSON is empty.');
  if (release.draft) fail('Release is still a draft.');
  const tag = release.tag_name;
  if (tag !== `v${version}`) fail(`Release tag ${tag} does not match README version v${version}.`);
  const url = release.html_url;
  if (!/^https:\/\/github\.com\/[^\s"'<>]+$/.test(url ?? '')) fail('Release has no valid html_url.');
  const published = String(release.published_at ?? '');
  if (!/^\d{4}-\d{2}-\d{2}T/.test(published)) fail('Release has no published_at date.');
  const installerName = `RayCraft_${version}_x64-setup.exe`;
  const asset = (release.assets ?? []).find((a) => a.name === installerName);
  if (!asset) fail(`Release has no asset ${installerName}.`);
  if (!(asset.size > 0)) fail(`Asset ${installerName} has no size.`);
  const digest = String(asset.digest ?? '').match(/^sha256:([0-9a-f]{64})$/i);
  if (!digest) fail(`Asset ${installerName} has no sha256 digest.`);
  if (!/^https:\/\/github\.com\/[^\s"'<>]+$/.test(asset.browser_download_url ?? '')) {
    fail(`Asset ${installerName} has no valid download URL.`);
  }
  return {
    version,
    url,
    date: published.slice(0, 10),
    installerName,
    installerUrl: asset.browser_download_url,
    sizeMb: (asset.size / 1e6).toFixed(1),
    sha256: digest[1].toUpperCase(),
  };
}

function generated(facts, sections) {
  const [y, m, d] = facts.date.split('-');
  const file = `<a href="${escapeHtml(facts.installerUrl)}"><code>${escapeHtml(facts.installerName)}</code></a>`;
  const hash = `<code style="word-break: break-all;">${facts.sha256}</code>`;
  const v = escapeHtml(facts.version);
  const items = (lang) => sections[lang].map((b) => `<li>${inlineMarkdown(b)}</li>`);
  return {
    en: {
      'rel-tag': `New in ${v}`,
      'rel-h': `What's new in ${v}`,
      'rel-list': items('en').join(''),
      'inst-desc': `Installer ${file} · ${facts.sizeMb} MB · released ${facts.date} · SHA-256 ${hash}. It uses German on German Windows, otherwise English.`,
    },
    de: {
      'rel-tag': `Neu in ${v}`,
      'rel-h': `Neu in ${v}`,
      'rel-list': items('de').join(''),
      'inst-desc': `Installer ${file} · ${facts.sizeMb.replace('.', ',')} MB · veröffentlicht am ${d}.${m}.${y} · SHA-256 ${hash}. Er ist auf deutschem Windows deutsch, sonst englisch.`,
    },
    enItems: items('en'),
  };
}

// JSON string literal that is also safe inside <script>.
const jsString = (s) => JSON.stringify(s).replace(/<\//g, '<\\/');

function replaceOnce(html, re, replacement, what) {
  const matches = html.match(new RegExp(re.source, re.flags.includes('g') ? re.flags : `${re.flags}g`));
  if (!matches || matches.length !== 1) fail(`index.html: expected exactly one ${what}, found ${matches ? matches.length : 0}.`);
  return html.replace(re, replacement);
}

function replaceBlock(html, name, inner, indent, isJs) {
  const open = isJs ? `// release:${name}` : `<!-- release:${name}`;
  const close = isJs ? `// /release:${name}` : `<!-- /release:${name} -->`;
  const start = html.indexOf(open);
  const end = html.indexOf(close);
  if (start < 0 || end < 0 || end < start || html.indexOf(open, start + 1) >= 0 || html.indexOf(close, end + 1) >= 0) {
    fail(`index.html: marker pair "${name}" missing or duplicated.`);
  }
  const headEnd = html.indexOf('\n', start) + 1;
  const lineStart = html.lastIndexOf('\n', end) + 1;
  const body = inner.map((l) => `${indent}${l}\n`).join('');
  return html.slice(0, headEnd) + body + html.slice(lineStart);
}

export function updateIndex(html, facts, sections) {
  if (html.includes('<version>')) fail('index.html contains a raw "<version>" placeholder.');
  const g = generated(facts, sections);
  const v = facts.version;

  html = replaceOnce(html, new RegExp(`(<title>[^<]*\\(v)${VERSION_RE}(\\)</title>)`), `$1${v}$2`, 'version in <title>');
  html = replaceOnce(html, new RegExp(`(<span class="brand-badge">)v?${VERSION_RE}(</span>)`), `$1${v}$2`, 'brand badge');
  const spanRe = new RegExp(`(<span class=['"]rc-version['"]>)[^<]*(</span>)`, 'g');
  const spans = html.match(spanRe)?.length ?? 0;
  if (spans !== EXPECTED_VERSION_SPANS) {
    fail(`index.html: expected ${EXPECTED_VERSION_SPANS} rc-version spans, found ${spans}.`);
  }
  html = html.replace(spanRe, `$1${v}$2`);
  html = replaceOnce(
    html,
    /(<a class="btn btn-primary" href=")[^"]*(" [^>]*id="btn-download">)/,
    `$1${escapeHtml(facts.url)}$2`,
    'download button',
  );
  html = replaceOnce(html, /(<pre>Get-FileHash \.\\)[^<]*(<\/pre>)/, `$1${facts.installerName}$2`, 'Get-FileHash line');

  html = replaceBlock(
    html,
    'news-card',
    [
      `<span class="card-tag gold" data-i18n="rel-tag">${g.en['rel-tag']}</span>`,
      `<h3 data-i18n="rel-h">${g.en['rel-h']}</h3>`,
      '<ul data-i18n="rel-list">',
      ...g.enItems.map((li) => `  ${li}`),
      '</ul>',
    ],
    '            ',
    false,
  );
  html = replaceBlock(html, 'inst-desc', [`<p data-i18n="inst-desc">${g.en['inst-desc']}</p>`], '          ', false);
  for (const lang of ['de', 'en']) {
    html = replaceBlock(
      html,
      lang,
      Object.entries(g[lang]).map(([k, val]) => `${jsString(k)}: ${jsString(val)},`),
      '        ',
      true,
    );
  }
  if (html.includes('<version>')) fail('index.html still contains a raw "<version>" placeholder.');
  return html;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const readmePath = path.resolve(args.readme ?? 'README.md');
  const version = readmeVersion(fs.readFileSync(readmePath, 'utf8'));
  if (args['print-readme-version']) {
    process.stdout.write(`${version}\n`);
    return;
  }
  if (!args['release-json']) fail('--release-json is required.');
  const release = JSON.parse(fs.readFileSync(path.resolve(args['release-json']), 'utf8'));
  const facts = releaseFacts(release, version);
  const { sections, warnings } = notesSections(release.body);
  for (const w of warnings) console.log(`::warning::${w}`);

  const indexPath = path.resolve(args.index ?? 'index.html');
  const outPath = path.resolve(args.out ?? indexPath);
  const before = fs.readFileSync(indexPath, 'utf8');
  const after = updateIndex(before, facts, sections);
  const current = fs.existsSync(outPath) ? fs.readFileSync(outPath, 'utf8') : null;
  if (current === after) {
    console.log(`index.html already up to date for ${version}.`);
    return;
  }
  fs.writeFileSync(outPath, after, 'utf8');
  console.log(
    `index.html updated for ${version}: ${facts.installerName}, ${facts.sizeMb} MB, ${facts.date}, ` +
      `SHA-256 ${facts.sha256}, ${sections.en.length} EN / ${sections.de.length} DE notes.`,
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    main();
  } catch (err) {
    if (err instanceof UpdateError) {
      console.error(`::error::${err.message}`);
      process.exit(1);
    }
    throw err;
  }
}
