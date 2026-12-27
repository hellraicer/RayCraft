import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { Md5 } from '@/utils/md5';

const nodeMd5 = (bytes: Uint8Array) => createHash('md5').update(bytes).digest('hex');

test('Md5 matches the known digests of empty and short input', () => {
  assert.equal(new Md5().hex(), 'd41d8cd98f00b204e9800998ecf8427e');
  assert.equal(new Md5().update(new TextEncoder().encode('abc')).hex(), '900150983cd24fb0d6963f7d28e17f72');
});

test('Md5 fed in uneven pieces equals the digest of the whole', () => {
  const bytes = new Uint8Array(300_007);
  for (let i = 0; i < bytes.length; i += 1) bytes[i] = (i * 31 + 7) & 0xff;
  for (const piece of [1, 55, 56, 63, 64, 65, 4096, 100_000]) {
    const md5 = new Md5();
    for (let offset = 0; offset < bytes.length; offset += piece) md5.update(bytes.subarray(offset, offset + piece));
    assert.equal(md5.hex(), nodeMd5(bytes), `piece ${piece}`);
  }
});
