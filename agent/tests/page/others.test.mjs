import assert from 'node:assert/strict';
import test from 'node:test';
import { ask, helpers, readOthers, told } from '../../src/web/page/others.js';

test('what a computer says of its cards is read with care', () => {
  assert.deepEqual(readOthers({}), { macs: [], wakes: false });
  assert.deepEqual(readOthers({ macs: 'x', wakes_others: 1 }), { macs: [], wakes: false });
  const good = '02:00:00:00:00:01';
  assert.deepEqual(readOthers({ macs: [good, good.replace('02', 'GG'), 7, `${good}:00`, '', `x${good}`], wakes_others: true }), { macs: [good], wakes: true });
  assert.equal(readOthers({ macs: Array(9).fill(good) }).macs.length, 4);
});

test('only computers that wake others are offered, and never the one that is off', () => {
  const b = { place: 'b', macs: ['02:00:00:00:00:01'], wakes: true };
  const list = [b, { place: 'a', wakes: true }, { place: 'c', wakes: false }, { place: 'd' }];
  assert.deepEqual(helpers(list, b).map((m) => m.place), ['a']);
  for (const none of [null, undefined, {}, { place: 'b', macs: [] }]) assert.deepEqual(helpers(list, none), []);
});

test('the answer is waited for, not for ever, and nothing else is taken for it', async () => {
  const sent = [];
  let hear;
  const asked = ask({ send: (t) => sent.push(JSON.parse(t)) }, ['02:00:00:00:00:01'], (f) => { hear = f; });
  assert.deepEqual(sent, [{ type: 'WakeOther', payload: { target_id: 'this', macs: ['02:00:00:00:00:01'] } }]);
  for (const other of ['', '{', 'null', '{"type":"Woken","payload":{"ok":true}}', '{"type":"Error","payload":{"message":"busy"}}']) hear(other);
  hear('{"type":"WokeOther","payload":{"target_id":"this","status":"sent"}}');
  assert.equal(await asked, 'sent');
  // An older PhoLink says nothing.
  assert.equal(await ask({ send() {} }, [], () => {}, 20), 'silent');
});

test('everything that may come of it is said, and only "sent" is said to be sent', () => {
  for (const status of ['sent', 'off', 'slow', 'bad', 'failed', 'refused', 'silent', '', 'x']) {
    const text = told(status, 'B-pc', 'A-pc');
    assert.ok(text.length > 10, status);
    assert.equal(/sent the signal|đã gửi lệnh/.test(text), status === 'sent', status);
  }
});
