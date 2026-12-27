/**
 * Rename of the headless programs (raycraft-cli, raycraft-mesh-repair): every place that reads,
 * checks, moves aside, restores or ends them knows the old (dragonfruit-*) and the new names.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

import { headlessLayout } from '../../../../scripts/headless/runtimeLayout';

const REPO = path.resolve(process.cwd());
const NEW_PROGRAMS = ['raycraft-cli', 'raycraft-mesh-repair'];
const OLD_PROGRAMS = ['dragonfruit-cli', 'dragonfruit-mesh-repair'];
const BS = String.fromCharCode(92);

test('installer hook: list, set-aside, restore and process end know old and new names', () => {
  const nsh = fs.readFileSync(path.join(REPO, 'src-tauri', 'nsis', 'headless-hooks.nsh'), 'utf8');
  const count = (needle: string) => nsh.split(needle).length - 1;
  for (const name of [...NEW_PROGRAMS, ...OLD_PROGRAMS]) {
    const rel = `bin${BS}${name}.exe`;
    // Program list (running check, deleting aside copies, uninstall) and the set-aside before the copy.
    assert.equal(count(`StrCpy $R1 "${rel}"`), 2, `${name}: program list + set-aside`);
    // Put back after a failed or cancelled installation.
    assert.equal(count(`RC_HL_UNDO_ASIDE`) > 0 && nsh.includes(` "${rel}"`), true);
    const undo = nsh.split('\n').filter((l) => l.includes('!insertmacro RC_HL_UNDO_ASIDE') && l.includes(`"${rel}"`));
    assert.equal(undo.length, 1, `${name}: restore`);
    // Ending the running process (regex in the PowerShell command, backslashes doubled).
    assert.ok(nsh.includes(`bin${BS}${BS}${name}`), `${name}: process end`);
  }
  for (const v of ['RC_AsideCli', 'RC_AsideMesh', 'RC_AsideOldCli', 'RC_AsideOldMesh']) {
    assert.ok(nsh.includes(`Var ${v}`), `Var ${v}`);
    assert.ok(nsh.includes(`StrCpy $${v} ""`), `${v} reset`);
    assert.ok(nsh.includes(`StrCpy $${v} $R5`), `${v} filled`);
  }
});

test('RUNNING_PROGRAMS (Rust) lists old and new program names', () => {
  const rs = fs.readFileSync(path.join(REPO, 'src-tauri', 'src', 'headless_info.rs'), 'utf8');
  for (const name of [...NEW_PROGRAMS, ...OLD_PROGRAMS]) assert.ok(rs.includes(`bin${BS}${BS}${name}.exe`), name);
});

test('bundle build produces the new program names and no old ones', () => {
  const mjs = fs.readFileSync(path.join(REPO, 'scripts', 'headless', 'build-headless-bundle.mjs'), 'utf8');
  for (const name of NEW_PROGRAMS) assert.ok(mjs.includes(`bin: \`${name}`), name);
  for (const name of OLD_PROGRAMS) assert.ok(!mjs.includes(`bin: \`${name}`), `${name} is no longer built`);
});

test('layout: new names, fallback to old ones, DRAGONFRUIT_CLI_PATH still wins', () => {
  const g = globalThis as { __RAYCRAFT_HEADLESS_BUNDLE__?: boolean };
  const before = g.__RAYCRAFT_HEADLESS_BUNDLE__;
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'raycraft-layout-'));
  try {
    const bin = path.join(root, 'bin');
    fs.mkdirSync(bin, { recursive: true });
    const moduleUrl = pathToFileURL(path.join(root, 'raycraft-headless.mjs')).href;
    const exe = process.platform === 'win32' ? '.exe' : '';
    g.__RAYCRAFT_HEADLESS_BUNDLE__ = true;
    const env = { RAYCRAFT_HEADLESS_DATA: path.join(root, 'data') };

    let l = headlessLayout(env, moduleUrl);
    assert.equal(path.basename(l.dragonfruitCliExe), `raycraft-cli${exe}`);
    assert.equal(path.basename(l.meshRepairExe), `raycraft-mesh-repair${exe}`);

    fs.writeFileSync(path.join(bin, `dragonfruit-cli${exe}`), 'x');
    fs.writeFileSync(path.join(bin, `dragonfruit-mesh-repair${exe}`), 'x');
    l = headlessLayout(env, moduleUrl);
    assert.equal(path.basename(l.dragonfruitCliExe), `dragonfruit-cli${exe}`);
    assert.equal(path.basename(l.meshRepairExe), `dragonfruit-mesh-repair${exe}`);

    fs.writeFileSync(path.join(bin, `raycraft-cli${exe}`), 'x');
    fs.writeFileSync(path.join(bin, `raycraft-mesh-repair${exe}`), 'x');
    l = headlessLayout(env, moduleUrl);
    assert.equal(path.basename(l.dragonfruitCliExe), `raycraft-cli${exe}`);
    assert.equal(path.basename(l.meshRepairExe), `raycraft-mesh-repair${exe}`);

    l = headlessLayout({ ...env, DRAGONFRUIT_CLI_PATH: path.join(root, 'eigen.exe') }, moduleUrl);
    assert.equal(l.dragonfruitCliExe, path.join(root, 'eigen.exe'));
  } finally {
    g.__RAYCRAFT_HEADLESS_BUNDLE__ = before;
    fs.rmSync(root, { recursive: true, force: true });
  }
});
