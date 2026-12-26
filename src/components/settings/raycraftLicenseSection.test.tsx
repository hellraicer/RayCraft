import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '@lingui/react';
import { i18n } from '@/i18n';
import { RayCraftLicenseSection, sourceCodeUrl, THIRD_PARTY_LICENSES_PATH } from './RayCraftLicenseSection';

test('source link points to the RayCraft tag of this version, never to the original', () => {
  assert.equal(sourceCodeUrl('0.4.0-beta.1'), 'https://github.com/hellraicer/RayCraft/tree/v0.4.0-beta.1');
  assert.equal(sourceCodeUrl('0.0.0', 'abc1234'), 'https://github.com/hellraicer/RayCraft/tree/abc1234');
  assert.equal(sourceCodeUrl('', ''), 'https://github.com/hellraicer/RayCraft');
});

test('About section names licence, origin and source link', () => {
  const html = renderToStaticMarkup(
    <I18nProvider i18n={i18n}>
      <RayCraftLicenseSection version="0.4.0-beta.1" />
    </I18nProvider>,
  );
  assert.match(html, /AGPL-3\.0/);
  assert.match(html, /DragonFruit 0\.3\.3/);
  assert.match(html, /not the original DragonFruit/);
  assert.match(html, /hellraicer\/RayCraft\/tree\/v0\.4\.0-beta\.1/);
});

test('third-party licence file ships with the app and the installer', () => {
  const root = process.cwd();
  const file = join(root, 'public', THIRD_PARTY_LICENSES_PATH);
  assert.ok(existsSync(file), 'run scripts/licenses/generate-third-party-licenses.mjs');
  assert.match(readFileSync(file, 'utf8'), /--- Rust crates ---[\s\S]*--- npm packages/);
  const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.windows.conf.json'), 'utf8'));
  const resources = conf.bundle.resources as Record<string, string>;
  assert.equal(resources['../public/licenses/THIRD_PARTY_LICENSES.txt'], 'licenses/THIRD_PARTY_LICENSES.txt');
  assert.equal(resources['../LICENSE'], 'licenses/LICENSE.txt');
  assert.equal(resources['../NOTICE.md'], 'licenses/NOTICE.md');
});
