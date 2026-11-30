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

// What is kept is replaced by nothing but a key a computer took, with a right
// password: whoever else has that computer's page open cannot lose it for them.
test('the passkey that is kept stays until a computer took another', async () => {
  const box = new Map();
  globalThis.localStorage = { getItem: (k) => box.get(k) ?? null, setItem: (k, v) => box.set(k, v) };
  globalThis.location = { hostname: 'voidthrum.github.io' };
  const asked = [];
  let there = false;
  let n = 0;
  const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify']);
  const spki = await crypto.subtle.exportKey('spki', pair.publicKey);
  Object.defineProperty(globalThis.navigator, 'credentials', { configurable: true, value: {
    get: async () => { asked.push('get'); if (!there) throw new DOMException('no', 'NotAllowedError'); return {}; },
    create: async () => { asked.push('create'); return { rawId: Uint8Array.of(++n), response: { getPublicKey: () => spki } }; },
  } });
  const { ASK, kept, remembered, toRemember } = await import('../../src/web/page/passkey.js');
  const go = (more, signal = new AbortController().signal) => toRemember({ known: false, who: 'a', fresh: false, ...more }, signal);
  const said = () => asked.splice(0).join();
  // The first one: made, and kept only once it was taken.
  const first = await go({});
  assert.deepEqual([said(), kept()], ['create', null]);
  assert.equal(await go({}), first, 'after a wrong password: the same one');
  assert.equal(said(), '');
  remembered(first);
  assert.deepEqual(kept(), first);
  // There: one touch. Cancelled: asked, not made.
  there = true;
  assert.deepEqual(await go({}), first);
  there = false;
  said();
  assert.equal(await go({}), ASK);
  assert.deepEqual([said(), kept()], ['get', first]);
  assert.deepEqual(await go({ known: true }), first);
  assert.equal(said(), '');
  // Wanted: made, and the old one stays until then; for that computer only.
  const second = await go({ fresh: true });
  assert.deepEqual([said(), kept()], ['create', first]);
  assert.equal(await go({}), second);
  assert.equal(await go({ who: 'b' }), ASK);
  assert.deepEqual(kept(), first);
  remembered(second);
  assert.deepEqual(kept(), second);
  // Gone elsewhere meanwhile: nothing is made.
  const gone = new AbortController();
  gone.abort();
  said();
  assert.equal(await go({}, gone.signal), null);
  assert.equal(await go({ fresh: true, who: 'c' }, gone.signal), null);
  assert.ok(!said().includes('create'));
});
