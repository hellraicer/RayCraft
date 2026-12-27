import { test } from 'node:test';
import assert from 'node:assert/strict';

import { isDragonfruitTempArtifactPath } from '../fileHandling';

test('temp artifacts are recognised under the new and the old prefix', () => {
  assert.equal(isDragonfruitTempArtifactPath('C:/Temp/raycraft-slice-123.goo'), true);
  assert.equal(isDragonfruitTempArtifactPath('/tmp/dragonfruit-slice-123.goo'), true);
  assert.equal(isDragonfruitTempArtifactPath('/tmp/other-slice-123.goo'), false);
  assert.equal(isDragonfruitTempArtifactPath(null), false);
});
