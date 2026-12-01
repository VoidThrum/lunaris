import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { MOST, Sending, told } from '../../src/web/page/files.js';

const PART = 32768;
const of = (bytes, name = 'a.bin') => ({ name, size: bytes.length, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length) });
const random = (n) => Uint8Array.from({ length: n }, (_, i) => (i * 7919) % 253);

test('nothing of it is sent before the person there says yes', async () => {
  const sent = [];
  const s = new Sending(of(random(10)), (m) => sent.push(m), () => {});
  assert.deepEqual(sent, [{ action: 'offer', name: 'a.bin', n: 10 }]);
  for (const action of ['waiting', 'ack', 'done']) await s.received({ action, n: 10, name: 'x', status: '' });
  assert.equal(sent.length, 1);
  assert.equal(s.state, 'asking');
  await s.received({ action: 'refused', status: 'denied' });
  await s.received({ action: 'go', n: PART, name: 'a.bin' });
  assert.deepEqual([sent.length, s.state, s.why], [1, 'over', 'denied']);
});

test('it arrives whole and in order, and no more is under way than may be', async () => {
  for (const size of [0, 1, PART, PART * 40 + 3]) {
    const bytes = random(size);
    const sent = [];
    const s = new Sending(of(bytes), (m) => sent.push(m), () => {});
    await s.received({ action: 'go', n: PART, name: 'kept.bin' });
    let written = 0;
    const got = [];
    for (let i = 1; i < sent.length; i++) {
      const m = sent[i];
      if (m.action !== 'data') continue;
      const part = Buffer.from(m.data, 'base64');
      assert.ok(part.length > 0 && part.length <= PART);
      got.push(part);
      assert.ok(got.reduce((n, p) => n + p.length, 0) - written <= 16 * PART, 'the computer takes no more');
      // Told late: every third time.
      if (got.length % 3 === 0 || sent.slice(i + 1).length === 0) { written = got.reduce((n, p) => n + p.length, 0); await s.received({ action: 'ack', n: written }); }
    }
    assert.deepEqual(Buffer.concat(got), Buffer.from(bytes));
    assert.deepEqual(sent.at(-1), { action: 'end', data: createHash('sha256').update(bytes).digest('hex') });
    assert.equal(sent.filter((m) => m.action === 'end').length, 1);
    await s.received({ action: 'done', name: 'kept (1).bin', n: size });
    assert.equal(s.state, 'done');
    assert.match(told(s), /kept \(1\)\.bin/);
  }
});

test('"done" before all was sent is not believed', async () => {
  const s = new Sending(of(random(PART * 40)), () => {}, () => {});
  await s.received({ action: 'go', n: PART, name: 'x' });
  await s.received({ action: 'done', name: 'x', n: 1 });
  assert.equal(s.state, 'sending');
  // Nor is more said to be written than was sent.
  await s.received({ action: 'ack', n: 1e12 });
  assert.ok(s.share <= 1 && s.written <= s.sent);
});

test('too big is not even offered; cancelling and losing the connection end it', async () => {
  const sent = [];
  assert.equal(new Sending({ name: 'x', size: MOST + 1 }, (m) => sent.push(m), () => {}).why, 'big');
  assert.equal(sent.length, 0);
  const s = new Sending(of(random(5)), (m) => sent.push(m), () => {});
  s.cancel();
  s.cancel();
  assert.deepEqual(sent.map((m) => m.action), ['offer', 'cancel']);
  const l = new Sending(of(random(5)), () => {}, () => {});
  l.over('gone');
  assert.match(told(l), /ngắt|cut off/);
});

test('a file that changed or cannot be read is not sent', async () => {
  for (const arrayBuffer of [async () => new ArrayBuffer(3), async () => { throw new Error('gone'); }]) {
    const sent = [];
    const s = new Sending({ name: 'x', size: 5, arrayBuffer }, (m) => sent.push(m.action), () => {});
    await s.received({ action: 'go', n: PART, name: 'x' });
    assert.deepEqual([sent, s.why], [['offer', 'cancel'], 'unreadable']);
  }
});

test('whatever comes of it is said, and only "done" is said to have arrived', () => {
  const file = { name: 'x', size: 1 };
  for (const why of ['big', 'off', 'denied', 'timeout', 'unattended', 'many', 'full', 'folder', 'name', 'unreadable', 'cancelled', 'busy', 'broken', 'disk', 'quiet', 'gone', 'constructor', '']) {
    const text = told({ state: 'over', why, file, share: 0 });
    assert.ok(typeof text === 'string' && text.length > 10 && !/^Sent|^Đã gửi/.test(text), why);
  }
});
