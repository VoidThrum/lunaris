// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import { black, STILL, TRIES, Wake, Watch } from '../../src/web/page/wake.js';

const picture = (value, n = 100) => new Uint8ClampedArray(n * 4).fill(value);

test('black is when nothing is lit', () => {
  assert.ok(black(picture(0)));
  assert.ok(black(picture(16)), 'as a compressed black comes');
  const one = picture(0);
  one[50 * 4 + 2] = 200;
  assert.ok(!black(one));
  assert.ok(!black(picture(40)));
  assert.ok(!black(new Uint8ClampedArray(0)));
});

test('a word when it stays black, not for a dark picture that moves', () => {
  const w = new Watch();
  assert.ok(!w.look(picture(0), 0));
  assert.ok(!w.look(picture(0), STILL - 1));
  assert.ok(w.look(picture(0), STILL));
  // Something in it moves.
  const m = new Watch();
  for (let i = 0; i < 60; i++) assert.ok(!m.look(picture(i % 2 ? 3 : 20), i * 1000));
  // The encoder's own noise is no movement.
  const e = new Watch();
  for (let i = 0; i < 5; i++) e.look(picture(i % 2 ? 1 : 4), i * 1000);
  assert.ok(e.look(picture(2), STILL));
  // Put away: not again, until something was seen.
  w.dismiss();
  assert.ok(!w.look(picture(0), 1e6));
  assert.ok(!w.look(null, 1e6));
  assert.ok(!w.look(picture(0), 2e6));
  w.look(picture(200), 3e6);
  assert.ok(!w.look(picture(0), 4e6));
  assert.ok(w.look(picture(0), 4e6 + STILL));
  // No picture is not a black one.
  const n = new Watch();
  n.look(picture(0), 0);
  n.look(null, STILL);
  assert.ok(!n.look(picture(0), STILL + 1));
});

const made = (see) => {
  let time = 0;
  let id = 0;
  const timers = new Map();
  const clock = { now: () => time, later: (f, ms) => { timers.set(++id, { f, at: time + ms }); return id; }, never: (n) => timers.delete(n) };
  const log = [];
  const states = [];
  const w = new Wake({ nudge: () => log.push(`nudge@${time}`), again: (n) => log.push(`again${n}@${time}`), look: () => see({ time, log }), changed: () => states.push(w.state) }, clock);
  const go = (ms) => {
    const end = time + ms;
    for (;;) {
      const next = [...timers].filter(([, x]) => x.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) break;
      timers.delete(next[0]);
      time = next[1].at;
      next[1].f();
    }
    time = end;
  };
  return { w, log, states, go, timers };
};

test('lit, then the picture anew, and done when there is something to see', () => {
  const x = made(({ time }) => (time < 3000 ? 'none' : 'picture'));
  assert.ok(x.w.start());
  assert.deepEqual(x.log, ['nudge@0']);
  x.go(1400);
  assert.equal(x.log.length, 1, 'the screen needs its time');
  x.go(100);
  assert.deepEqual(x.log, ['nudge@0', 'again1@1500']);
  x.go(60000);
  assert.deepEqual([x.w.state, x.w.n, x.log.length, x.timers.size], ['done', 1, 2, 0]);
  assert.deepEqual(x.states, ['waking', 'fetching', 'done']);
});

test('a black picture has a moment, and a dark screen is no loop', () => {
  const late = made(({ time }) => (time < 3500 ? 'black' : 'picture'));
  late.w.start();
  late.go(60000);
  assert.deepEqual([late.w.state, late.w.n], ['done', 1]);
  for (const [seen, state] of [['black', 'dark'], ['none', 'none']]) {
    const x = made(() => seen);
    x.w.start();
    x.go(10 * 60000);
    assert.deepEqual([x.w.state, x.w.n, x.timers.size], [state, TRIES, 0]);
    assert.equal(x.log.filter((l) => l.startsWith('nudge')).length, TRIES);
    const at = x.log.filter((l) => l.startsWith('nudge')).map((l) => Number(l.split('@')[1]));
    assert.ok(at.every((t, i) => !i || t - at[i - 1] > 1000), 'at most one a second');
    assert.ok(x.w.start(), 'once more, when the person says so');
  }
});

test('pressed twice there is one; ended, nothing more is done', () => {
  const x = made(() => 'none');
  assert.ok(x.w.start());
  assert.ok(!x.w.start());
  x.go(2000);
  assert.ok(!x.w.start());
  assert.deepEqual(x.log, ['nudge@0', 'again1@1500']);
  x.w.stop();
  x.go(60000);
  assert.deepEqual([x.w.state, x.log.length, x.timers.size], ['idle', 2, 0]);
  const y = made(() => 'none');
  y.w.start();
  y.w.stop();
  y.go(60000);
  assert.deepEqual(y.log, ['nudge@0']);
});
