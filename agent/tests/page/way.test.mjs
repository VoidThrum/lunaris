// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.location = { origin: 'https://voidthrum.github.io' };
const { Wire, readLink } = await import('../../src/web/page/way.js');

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

/** A connection whose other side says what it is told to. */
const wired = () => {
  let out;
  const log = { closed: 0, taken: 0 };
  const readable = new ReadableStream({ start: (c) => { out = c; }, pull: () => { log.taken++; }, cancel: () => { log.cancelled = true; } }, { highWaterMark: 0 });
  const wire = new Wire({ close: () => { log.closed++; } }, { readable, writable: new WritableStream() });
  const say = async (text) => { try { out.enqueue(new TextEncoder().encode(text)); } catch { log.refused = true; } await new Promise((r) => setTimeout(r, 2)); };
  return { wire, say, log };
};

test('before it is signed in a computer cannot fill the memory', async () => {
  const a = wired();
  for (let i = 0; i < 300 && !a.wire.gone; i++) await a.say('x'.repeat(1024));
  assert.ok(a.wire.gone && a.log.closed && a.log.cancelled);
  await a.say('x');
  assert.ok(a.log.refused, 'nothing more is taken');
  const whole = wired();
  await whole.say(`${'x'.repeat(300 * 1024)}\n`);
  assert.ok(whole.wire.gone, 'in one piece, with its end');
  const many = wired();
  await many.say('{"type":"a"}\n'.repeat(65));
  assert.ok(many.wire.gone && many.wire.lines.length === 0, 'lines nobody takes');
  const large = wired();
  for (let i = 0; i < 3; i++) await large.say(`{"type":"${'a'.repeat(100 * 1024)}"}\n`);
  assert.ok(large.wire.gone);
  const broken = wired();
  await broken.say('{\n');
  assert.ok(broken.wire.gone);
});

test('what a computer really says passes', async () => {
  const x = wired();
  const answer = x.wire.ask('login');
  const addresses = 'a'.repeat(100 * 1024);
  await x.say(`{"id":1,"addresses":"${addresses}"}\n{"type":"Chat"}`);
  await x.say('\n');
  assert.equal((await answer).addresses.length, addresses.length);
  assert.deepEqual(x.wire.lines, ['{"type":"Chat"}']);
  const got = [];
  x.wire.message = (line) => got.push(line);
  for (let i = 0; i < 200; i++) await x.say('{"type":"Terminal"}\n');
  await x.say(`{"type":"${'b'.repeat(1024 * 1024)}"}\n`);
  assert.ok(!x.wire.gone && got.length === 201);
  await x.say('c'.repeat(3 * 1024 * 1024));
  assert.ok(x.wire.gone);
});
