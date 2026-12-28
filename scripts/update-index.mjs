import fs from 'node:fs';
import path from 'node:path';

const readmePath = path.resolve('README.md');
const indexPath = path.resolve('index.html');

// 1. README lesen und RayCraft-Version extrahieren (z.B. 0.4.0-beta.11)
const readme = fs.readFileSync(readmePath, 'utf8');
const versionMatch =
  readme.match(/Version\s+`?v?(\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?)`?/i) ||
  readme.match(/Beta:[^0-9]*(\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?)/i) ||
  readme.match(/\b(\d+\.\d+\.\d+-[a-zA-Z0-9.]+)\b/);

if (!versionMatch) {
  console.error('Keine RayCraft-Versionsnummer in README.md gefunden.');
  process.exit(1);
}

const version = versionMatch[1];
console.log(`Gefundene RayCraft-Version: ${version}`);

// 2. index.html direkt im Root aktualisieren
let html = fs.readFileSync(indexPath, 'utf8');

html = html.replace(
  /(<span class="brand-badge">)v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(<\/span>)/g,
  `$1${version}$2`
);
html = html.replace(
  /(<title>[^<]*\()v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(\)<\/title>)/g,
  `$1v${version}$2`
);
html = html.replace(
  /(<strong>RayCraft<\/strong>\s*\()v?\d+\.\d+\.\d+(?:-[a-zA-Z0-9.]+)?(\))/g,
  `$1v${version}$2`
);

fs.writeFileSync(indexPath, html, 'utf8');
console.log(`index.html erfolgreich auf ${version} aktualisiert.`);
