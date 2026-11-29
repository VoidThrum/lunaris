// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import * as input from '../../src/web/page/input.js';

const list = (b) => [...new Uint8Array(b)];

test('packets are what the agent reads', () => {
  assert.deepEqual(list(input.absolute(0.5, 1, 7, { width: 1920, height: 1080 })), [1, 3, 192, 4, 55, 7, 128, 4, 56, 0, 0, 0, 7]);
  assert.deepEqual(list(input.relative(-1, 40000)), [0, 255, 255, 127, 255]);
  assert.deepEqual(list(input.button(3, true)), [2, 1, 3]);
  assert.deepEqual(list(input.wheel(0, -120)), [3, 0, 0, 255, 136]);
  assert.deepEqual(list(input.key(0xA2, true, 2)), [0, 1, 2, 0, 0xA2]);
});

test('the pointer lands on the very pixel, however wide the display', () => {
  for (const size of [1280, 1366, 1920, 2560, 3440, 3840, 5120, 7680]) {
    for (let p = 0; p < size; p++) {
      const v = new DataView(input.absolute(p / size, 0, 1, { width: size, height: 1080 }));
      // As the computer works it out (X11, Windows): rounded down.
      assert.equal(Math.floor((v.getInt16(1) * size) / v.getInt16(5)), p, `${p} of ${size}`);
    }
    const edge = new DataView(input.absolute(1, 1, 1, { width: size, height: size }));
    assert.deepEqual([edge.getInt16(1), edge.getInt16(3)], [size - 1, size - 1]);
  }
});

test('small wheel steps add up, and down is down', () => {
  const w = new input.Wheel();
  assert.equal(w.take(0, 40, 0), null);
  assert.equal(w.take(0, 40, 0), null);
  assert.deepEqual(w.take(0, 40, 0), [0, -120]);
  assert.deepEqual(new input.Wheel().take(0, 3, 1), [0, -120]);
  assert.deepEqual(new input.Wheel().take(0, -100, 0), [0, 120]);
});

test('everything held is let go, once', () => {
  const h = new input.Held();
  h.key(0xA2, true); h.key(0xA4, true); h.key(0x41, true); h.key(0x41, false);
  h.button(1, true);
  assert.deepEqual(h.release(), { keys: [[0xA4, false], [0xA4, true], [0xA4, false], [0xA2, false]], buttons: [1] });
  assert.deepEqual(h.release(), { keys: [], buttons: [] });
});

test('a click lands where it is seen, bars or not', () => {
  const box = { left: 10, top: 20, width: 1000, height: 1000 };
  assert.deepEqual(input.onPicture(510, 520, box, 1920, 1080), [0.5, 0.5]);
  const edge = input.onPicture(10, 520, box, 1920, 1080);
  assert.ok(Math.abs(edge[0]) < 1e-9 && edge[1] === 0.5);
  assert.equal(input.onPicture(510, 20, box, 1920, 1080)[1], 0);
  assert.equal(input.onPicture(510, 1020, box, 1920, 1080)[1], 1);
});

test('lines a decoder added are not shown', () => {
  const p = { width: 1920, height: 1080 };
  assert.deepEqual(input.shownSize({ width: 1920, height: 1088 }, p), p);
  assert.deepEqual(input.shownSize({ width: 1280, height: 720 }, p), { width: 1280, height: 720 });
  assert.deepEqual(input.shownSize(p, null), p);
});

test('what is asked stays within bounds', () => {
  const hd = { width: 1920, height: 1080 };
  assert.deepEqual(input.wanted('auto', hd, 144), { width: 1920, height: 1080, fps: 60, bitrate: 15000 });
  assert.equal(input.wanted('smooth', hd, 144).fps, 120);
  assert.equal(input.wanted('sharp', hd, 60).bitrate, 37500);
  assert.deepEqual([input.wanted('auto', { width: 7680, height: 4320 }, 60)].map((w) => [w.width, w.height]), [[3840, 2160]]);
  assert.ok(input.wanted('sharp', { width: 3840, height: 2160 }, 240).bitrate <= 150000);
});

test('every key has one code the agent can hold', () => {
  for (const [name, vk] of Object.entries(input.KEY_TO_VK)) assert.ok(vk > 0 && vk < 256, name);
});

test('text from a phone is told as what changed', () => {
  const B = input.BLANK;
  assert.deepEqual(list(input.text('é')), [1, 0, 2, 0xc3, 0xa9]);
  assert.deepEqual(input.typed(B, `${B}a`), { erase: 0, text: 'a' });
  // Telex and autocorrect change what is there already.
  assert.deepEqual(input.typed(`${B}vie`, `${B}việ`), { erase: 1, text: 'ệ' });
  assert.deepEqual(input.typed(`${B}teh`, `${B}the `), { erase: 2, text: 'he ' });
  assert.deepEqual(input.typed(B, ''), { erase: 1, text: '' });
  assert.deepEqual(input.typed(`${B}a😀`, `${B}a`), { erase: 1, text: '' });
});

test('a long text goes in parts that fit', () => {
  const long = '😀'.repeat(20000);
  const parts = input.pieces(long);
  assert.equal(parts.join(''), long);
  for (const p of parts) assert.ok(list(input.text(p)).length < 65535);
  assert.deepEqual(input.pieces(''), []);
});

test('a zoomed picture fills the window and keeps the place under the fingers', () => {
  const none = { scale: 1, x: 0, y: 0 };
  const two = input.pinched(none, 2, 400, 300, 0, 0, 800, 600);
  assert.deepEqual(two, { scale: 2, x: -400, y: -300 });
  assert.deepEqual(input.pinched(two, 1, 0, 0, 5000, 5000, 800, 600), { scale: 2, x: 0, y: 0 });
  assert.deepEqual(input.pinched(two, 1, 0, 0, -5000, -5000, 800, 600), { scale: 2, x: -800, y: -600 });
  assert.equal(input.pinched(two, 0.01, 0, 0, 0, 0, 800, 600).scale, 1);
  assert.equal(input.pinched(two, 100, 0, 0, 0, 0, 800, 600).scale, 5);
});
