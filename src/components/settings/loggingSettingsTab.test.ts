import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseLogLine } from '@/components/settings/LoggingSettingsTab';

test('parses the level-first format RayCraft writes', () => {
  const line = parseLogLine('[2026-12-27][14:03:11][WARN][dragonfruit_desktop] [slice] failed format=goo');
  assert.equal(line.level, 'warn');
  assert.equal(line.timestamp, '2026-12-27 14:03:11');
  assert.equal(line.target, 'dragonfruit_desktop');
  assert.equal(line.message, '[slice] failed format=goo');
});

test('still reads older target-first lines', () => {
  const line = parseLogLine('[2026-12-26][09:00:00][webview][INFO] Frontend logger attached');
  assert.equal(line.level, 'info');
  assert.equal(line.target, 'webview');
  assert.equal(line.message, 'Frontend logger attached');
});

test('targets with module paths keep their colons', () => {
  const line = parseLogLine('[2026-12-27][14:03:11][DEBUG][tauri_plugin_updater::updater] checking');
  assert.equal(line.level, 'debug');
  assert.equal(line.target, 'tauri_plugin_updater::updater');
});

test('unknown lines fall back to a keyword scan', () => {
  assert.equal(parseLogLine('thread main panicked: ERROR here').level, 'error');
  assert.equal(parseLogLine('plain text').level, 'unknown');
});
