import test from 'node:test';
import assert from 'node:assert/strict';
import { bytes, point, read, url64 } from '../../src/web/page/passkey.js';

test('base64url, both ways', () => {
  const all = Uint8Array.from({ length: 256 }, (_, i) => i);
  assert.doesNotMatch(url64(all), /[+/=]/);
  for (let n = 0; n < 5; n++) assert.deepEqual(bytes(url64(all.slice(n))), all.slice(n));
});

test('only a P-256 key is one', async () => {
  const spki = async (alg) => crypto.subtle.exportKey('spki', (await crypto.subtle.generateKey(alg, true, ['sign', 'verify'])).publicKey);
  const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify']);
  const raw = Buffer.from(await crypto.subtle.exportKey('raw', pair.publicKey)).toString('hex');
  assert.equal(point(await crypto.subtle.exportKey('spki', pair.publicKey)), raw);
  assert.equal(point(await spki({ name: 'ECDSA', namedCurve: 'P-384' })), null);
  assert.equal(point(new Uint8Array(0)), null);
});

test('what was kept is looked at', () => {
  const key = `04${'ab'.repeat(64)}`;
  assert.deepEqual(read(JSON.stringify({ id: 'a-_1', key, more: 1 })), { id: 'a-_1', key });
  for (const bad of [null, '', '{', '{}', 'null', JSON.stringify({ id: 'a b', key }), JSON.stringify({ id: 'a', key: '04' }), JSON.stringify({ id: 1, key: 2 })]) assert.equal(read(bad), null);
});
