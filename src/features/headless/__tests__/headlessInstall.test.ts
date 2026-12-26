/**
 * Headless part of the installer (R9-8): paths come from the installation and RayCraft's data
 * folder, never from a fixed build folder; the Claude Desktop entry carries them unchanged.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

import { APP_IDENTIFIER, headlessLayout, installedDataDir, isBundled } from '../../../../scripts/headless/runtimeLayout';
import { claudeDesktopEntry } from '../claudeDesktopEntry';

test('installed data folder: APPDATA, own override, portable rules', () => {
  const install = path.join('C:', 'Programme mit Leerzeichen', 'RayCraft Größe');
  assert.equal(
    installedDataDir({ APPDATA: path.join('D:', 'Nutzer ä', 'Roaming') }, install),
    path.join('D:', 'Nutzer ä', 'Roaming', APP_IDENTIFIER, 'headless'),
  );
  assert.equal(installedDataDir({ RAYCRAFT_HEADLESS_DATA: path.resolve('X ü') , APPDATA: 'D:\\a' }, install), path.resolve('X ü'));
  assert.equal(installedDataDir({ DRAGONFRUIT_DATA_DIR: path.resolve('P ö') }, install), path.join(path.resolve('P ö'), 'data', 'headless'));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rc portable ä '));
  try {
    fs.writeFileSync(path.join(dir, 'portable'), '');
    assert.equal(installedDataDir({ APPDATA: 'D:\\a' }, dir), path.join(dir, 'data', 'data', 'headless'));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('repo layout is unchanged outside the bundle', () => {
  assert.equal(isBundled(), false);
  const layout = headlessLayout({ RAYCRAFT_HEADLESS_ROOTS: 'a;;b' });
  assert.equal(layout.kind, 'repo');
  assert.deepEqual(layout.roots, ['a', 'b']);
  assert.equal(layout.dataDir, null);
  assert.ok(layout.tsCli.args.includes('tsx'));
  assert.ok(layout.meshRepairExe.includes(path.join('rust', 'dragonfruit-mesh-repair', 'target', 'release')));
});

test('Claude Desktop entry: node.exe of the installation, bundle and "mcp", JSON-escaped', () => {
  const nodeExe = 'C:\\Users\\Jörg Ä\\AppData\\Local\\RayCraft\\headless\\node\\node.exe';
  const script = 'C:\\Users\\Jörg Ä\\AppData\\Local\\RayCraft\\headless\\raycraft-headless.mjs';
  const text = claudeDesktopEntry({ nodeExe, script });
  const parsed = JSON.parse(text) as { mcpServers: { raycraft: { command: string; args: string[] } } };
  assert.equal(parsed.mcpServers.raycraft.command, nodeExe);
  assert.deepEqual(parsed.mcpServers.raycraft.args, [script, 'mcp']);
  assert.ok(text.includes('C:\\\\Users\\\\Jörg Ä'));
  assert.equal(text.includes('Hellraicer_Slicer'), false);
});
