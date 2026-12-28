import fs from 'node:fs';
import path from 'node:path';

const readmePath = path.resolve('README.md');
const docsSrc = path.resolve('docs');
const websiteDir = path.resolve('website');
const indexPath = path.join(websiteDir, 'index.html');
const docsDest = path.join(websiteDir, 'docs');

// 1. README lesen und Version extrahieren (z.B. 0.4.0-beta.11 oder 0.9.46)
const readme = fs.readFileSync(readmePath, 'utf8');
const versionMatch = readme.match(/\b(\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?)\b/);

if (!versionMatch) {
  console.error('Keine Versionsnummer in README.md gefunden.');
  process.exit(1);
}

const version = versionMatch[1];
console.log(`Gefundene Version: ${version}`);

// 2. Alle PNG-Bilder aus docs/ in das Website-Repo kopieren
if (fs.existsSync(docsSrc)) {
  fs.mkdirSync(docsDest, { recursive: true });
  for (const file of fs.readdirSync(docsSrc)) {
    if (file.endsWith('.png')) {
      fs.copyFileSync(path.join(docsSrc, file), path.join(docsDest, file));
      console.log(`Bild kopiert: docs/${file}`);
    }
  }
}

// 3. index.html aktualisieren (Version in Title, Badge & Footer)
let html = fs.readFileSync(indexPath, 'utf8');

// Ersetzt z.B. v0.9.46 oder 0.4.0-beta.11 im <title>, in Badges und im Footer
html = html.replace(
  /(<span class="(?:brand-)?badge">)(?:v)?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(<\/span>)/g,
  `$1v${version}$2`
);
html = html.replace(
  /(<title>[^<]*\()v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(\)<\/title>)/g,
  `$1v${version}$2`
);
html = html.replace(
  /(<strong>[^<]*<\/strong>\s*\()v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(\))/g,
  `$1v${version}$2`
);
html = html.replace(
  /(©\s*\d{4}\s+RayCraft[^<]*\()v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(\))/g,
  `$1v${version}$2`
);

fs.writeFileSync(indexPath, html, 'utf8');
console.log(`index.html erfolgreich auf v${version} aktualisiert.`);