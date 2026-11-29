// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import { TouchGestures, centered, fitBox, keptOver } from '../../src/web/page/touch.js';

const made = (mode) => {
  const log = [];
  let now = 0; let timers = [];
  const note = (name) => (...a) => log.push([name, ...a.map((v) => (typeof v === 'object' ? `${v.x},${v.y}` : Math.round(v * 100) / 100))].join(' '));
  const actions = Object.fromEntries(['moveBy', 'moveTo', 'button', 'scroll', 'pan', 'pinchStart', 'pinch', 'pinchEnd'].map((n) => [n, n === 'button' ? (b, d) => log.push(`button ${b} ${d ? 'down' : 'up'}`) : note(n)]));
  const g = new TouchGestures(mode, actions, {
    now: () => now,
    setTimeout: (fn, ms) => { const t = { fn, at: now + ms }; timers.push(t); return t; },
    clearTimeout: (t) => { timers = timers.filter((x) => x !== t); },
  });
  const pass = (ms) => { now += ms; const due = timers.filter((t) => t.at <= now); timers = timers.filter((t) => t.at > now); for (const t of due) t.fn(); };
  const at = (...p) => p.map(([x, y], id) => ({ id, x, y }));
  return { g, log, pass, at, take: () => log.splice(0) };
};

test('touchpad: the pointer moves with the finger, a tap clicks where it is', () => {
  const { g, pass, at, take } = made('trackpad');
  g.start(at([100, 100])); g.move(at([130, 120])); g.end([]);
  assert.deepEqual(take(), ['moveBy 30 20']);
  pass(1000);
  g.start(at([50, 50])); pass(80); g.end([]); pass(40);
  assert.deepEqual(take(), ['button 1 down', 'button 1 up']);
});

test('a long press and two fingers are the right button', () => {
  const { g, pass, at, take } = made('trackpad');
  g.start(at([10, 10])); pass(520); pass(40); g.end([]);
  assert.deepEqual(take(), ['button 3 down', 'button 3 up']);
  g.start(at([10, 10])); g.start(at([10, 10], [60, 10])); pass(100); g.end(at([10, 10])); g.end([]); pass(40);
  assert.deepEqual(take(), ['button 3 down', 'button 3 up']);
});

test('tap, then touch and drag', () => {
  const { g, pass, at, take } = made('trackpad');
  g.start(at([10, 10])); pass(50); g.end([]); pass(100);
  g.start(at([12, 12])); g.move(at([40, 12])); g.move(at([60, 12])); g.end([]);
  assert.deepEqual(take(), ['button 1 down', 'button 1 up', 'button 1 down', 'moveBy 28 0', 'moveBy 20 0', 'button 1 up']);
});

test('two fingers scroll or zoom, and end a drag', () => {
  const { g, pass, at, take } = made('trackpad');
  g.start(at([0, 0], [50, 0])); g.move(at([0, 40], [50, 40])); g.end([]);
  assert.deepEqual(take(), ['scroll 0 40']);
  g.start(at([0, 0], [50, 0])); g.move(at([0, 0], [100, 0])); g.end([]);
  assert.deepEqual(take(), ['pinchStart 25,0', 'pinch 2 50,0', 'pinchEnd']);
  g.start(at([10, 10])); pass(20); g.end([]); pass(50); take();
  g.start(at([10, 10])); g.move(at([40, 10])); g.start(at([40, 10], [80, 10]));
  assert.equal(take().at(-1), 'button 1 up');
});

test('direct: where the finger is; dragging moves the view', () => {
  const { g, pass, at, take } = made('direct');
  g.start(at([70, 80])); pass(50); g.end([]); pass(40);
  assert.deepEqual(take(), ['moveTo 70 80', 'button 1 down', 'button 1 up']);
  pass(1000);
  g.start(at([0, 0])); g.move(at([30, 0])); g.end([]);
  assert.deepEqual(take(), ['pan 30 0']);
});

test('what is held is let go when it all stops', () => {
  const { g, pass, at, take } = made('trackpad');
  g.start(at([10, 10])); pass(50); g.end([]); pass(100);
  g.start(at([10, 10])); g.move(at([50, 10])); take();
  g.reset();
  assert.deepEqual(take(), ['button 1 up']);
});

test('zoomed, the pointer is in the middle and the picture covers the area', () => {
  const area = { width: 400, height: 800 };
  const box = fitBox(400, 800, { width: 1600, height: 900 });
  assert.deepEqual(box, { x: 0, y: 287.5, w: 400, h: 225 });
  const z = centered(4, { x: 0.5, y: 0.5 }, area, box);
  assert.deepEqual(z, { scale: 4, x: -600, y: -1200 });
  const left = centered(4, { x: 0, y: 0.5 }, area, box);
  assert.ok(Math.abs(left.x) < 1e-9);
  assert.deepEqual(keptOver(1, 50, 50, area, box), { scale: 1, x: 0, y: 0 });
  assert.ok(Math.abs(keptOver(4, 9999, 0, area, box).x) < 1e-9);
  assert.equal(keptOver(4, -9999, 0, area, box).x, -1200);
});
