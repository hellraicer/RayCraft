import assert from 'node:assert/strict';
import fs from 'node:fs';
import test from 'node:test';

// The backend acknowledges the notice at once, so a missed notice never returns:
// it must stay until the user dismisses it (no expiry timer).
test('unclean-exit notice has no expiry and stays dismissible', () => {
  const src = fs.readFileSync(new URL('../UncleanExitNotice.tsx', import.meta.url), 'utf8');
  assert.ok(!/expiryMs/.test(src), 'expiryMs must not be set');
  assert.match(src, /dismissible:\s*true/);
});
