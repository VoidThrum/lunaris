// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.location = { origin: 'https://voidthrum.github.io' };
const { readLink } = await import('../../src/web/page/way.js');

const link = { n: 'máy-tính', p: 6868, a: ['192.168.1.5', 'fd00::1'], h: ['ab'.repeat(32)], s: 'cd'.repeat(16) };
const made = (o) => `#${Buffer.from(JSON.stringify(o)).toString('base64url')}`;

test('a link is read', () => {
  assert.deepEqual(readLink(made(link)), { name: 'máy-tính', port: 6868, addresses: link.a, hashes: link.h, secret: link.s, version: 1 });
  assert.equal(readLink(made({ ...link, v: 2 })).version, 2);
  for (const v of ['2', 3, null, true]) assert.equal(readLink(made({ ...link, v })).version, 1);
});

test('a link without a secret says where a computer is', () => {
  const { s: _, ...where } = link;
  assert.deepEqual(readLink(made(where)), { name: 'máy-tính', port: 6868, addresses: link.a, hashes: link.h, secret: null });
});

test('anything else is none', () => {
  for (const bad of ['', '#', '#x', '#!!', made([]), made(null), made({ ...link, n: 1 }), made({ ...link, p: 0 }), made({ ...link, p: 70000 }),
    made({ ...link, a: [] }), made({ ...link, a: ['evil.example'] }), made({ ...link, a: ['203.0.113.9'] }), made({ ...link, a: [...link.a, '8.8.8.8'] }), made({ ...link, a: ['1.2.3.4/x?'] }), made({ ...link, a: Array(17).fill('1.1.1.1') }),
    made({ ...link, h: [] }), made({ ...link, h: ['ab'] }), made({ ...link, s: 'x' }), made({ ...link, s: null }), made({ ...link, s: '' })]) assert.equal(readLink(bad), null, bad);
});
