// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as keys from '../../src/web/page/sendkeys.js';

const { combo, groups, label, named, ofCharacter, readOwn, risky, strokes, withOwn, withoutOwn } = keys;

test('pressed in order, let go in reverse', () => {
  assert.deepEqual(strokes(named('Ctrl+Alt+Delete')), [
    [0xA2, true, 2], [0xA4, true, 6], [0x2E, true, 6], [0x2E, false, 6], [0xA4, false, 2], [0xA2, false, 0]]);
  assert.deepEqual(strokes(named('Win')), [[0x5B, true, 8], [0x5B, false, 0]]);
  assert.deepEqual(strokes(named('Esc')), [[0x1B, true, 0], [0x1B, false, 0]]);
  // Whatever order they were chosen in.
  assert.deepEqual(strokes(combo(['meta', 'shift', 'alt', 'ctrl'], 0x41)).map(([vk]) => vk), [0xA2, 0xA4, 0xA0, 0x5B, 0x41, 0x41, 0x5B, 0xA0, 0xA4, 0xA2]);
});

test('of everything in the menu nothing stays down', () => {
  for (const os of ['windows', 'linux', undefined]) {
    for (const [, all] of groups(os)) {
      for (const c of all) {
        const down = [];
        for (const [vk, press] of strokes(c)) {
          if (press) down.push(vk);
          else assert.equal(down.pop(), vk, label(c));
        }
        assert.deepEqual(down, [], label(c));
      }
    }
  }
});

test('the computer presses every key there is here', () => {
  const rust = readFileSync(new URL('../../src/keys.rs', import.meta.url), 'utf8');
  const table = new Set([...rust.slice(0, rust.indexOf('];')).matchAll(/\(0x([0-9A-F]{2}), \d+, 0x[0-9A-F]{4}\)/g)].map((m) => parseInt(m[1], 16)));
  assert.ok(table.size > 100);
  for (const [name, vk] of [...keys.KEYS, ...Object.values(keys.MODIFIERS).map(([vk, , n]) => [n, vk])]) assert.ok(table.has(vk), name);
});

test('what was asked for is there', () => {
  const all = (os) => groups(os).flatMap(([, c]) => c.map(label));
  const linux = all('linux');
  for (const c of ['Ctrl+Alt+Delete', 'Alt+Tab', 'Alt+F4', 'Win', 'Win+D', 'Win+L', 'Win+R', 'Win+E', 'Ctrl+Shift+Esc', ...[...'CXVZASFWT'].map((l) => `Ctrl+${l}`),
    ...Array.from({ length: 12 }, (_, i) => `F${i + 1}`), 'Esc', 'Tab', 'Enter', 'Space', 'Backspace', 'Delete', 'Insert', 'Home', 'End', 'PgUp', 'PgDn', 'Print Screen', 'Pause',
    'Caps Lock', 'Num Lock', 'Scroll Lock', 'Menu', ...Array.from({ length: 7 }, (_, i) => `Ctrl+Alt+F${i + 1}`), 'Ctrl+Alt+T', 'Ctrl+Alt+L', 'Alt+F2', 'Mute', 'Vol −', 'Vol +']) assert.ok(linux.includes(c), c);
  assert.equal(new Set(linux).size, linux.length, 'each once');
  assert.ok(!all('windows').includes('Ctrl+Alt+F1') && all('windows').includes('Win+L'));
  assert.deepEqual(all(undefined), linux);
});

test('what closes or locks is asked about, also when it is put together here', () => {
  for (const c of ['Alt+F4', 'Win+L', 'Ctrl+W', 'Ctrl+Alt+Delete', 'Ctrl+Alt+L', 'Ctrl+Alt+F1', 'Ctrl+Alt+F7']) assert.ok(risky(named(c)), c);
  assert.ok(risky(combo(['alt'], 0x73)) && risky(combo(['shift', 'alt', 'ctrl'], 0x72)));
  for (const c of ['Alt+Tab', 'Ctrl+C', 'Delete', 'F4', 'Win', 'Win+D', 'Ctrl+Alt+T']) assert.ok(!risky(named(c)), c);
});

test('a typed character is the key it is on', () => {
  assert.deepEqual([...'aZ5;/ ?~'].map(ofCharacter), [0x41, 0x5A, 0x35, 0xBA, 0xBF, 0x20, 0xBF, 0xC0]);
  for (const c of ['ế', '', 'F1', '漢', '\n', 'toString']) assert.equal(ofCharacter(c), null);
});

test('own ones: what is kept is looked at, and bounded', () => {
  const a = combo(['ctrl'], 0x42);
  assert.deepEqual(readOwn(JSON.stringify([a, combo(['meta'], null)])), [a, { mods: ['meta'], vk: null }]);
  for (const bad of [null, '', '{', '{}', 'null', '5', '[null]', '[5]', '[[]]', JSON.stringify([{ mods: ['x'], vk: 65 }]), JSON.stringify([{ mods: [], vk: 999 }]), JSON.stringify([{ mods: [], vk: null }]),
    JSON.stringify([{ mods: 'ctrl', vk: 65 }]), JSON.stringify([{ mods: Array(50).fill('ctrl'), vk: 65 }]), JSON.stringify([{ mods: ['ctrl'], vk: '65' }])]) assert.deepEqual(readOwn(bad), [], String(bad));
  assert.deepEqual(readOwn(JSON.stringify([a, a, { ...a, more: 1 }])), [a]);
  assert.equal(readOwn(JSON.stringify(Array.from({ length: 26 }, (_, i) => combo([], 65 + i)))).length, keys.OWN);
  let own = [];
  for (let i = 0; i < keys.OWN; i++) own = withOwn(own, combo([], 65 + i));
  assert.equal(withOwn(own, combo([], 90)), null);
  assert.equal(withOwn(own, combo([], 65)), own);
  assert.equal(withoutOwn(own, combo([], 65)).length, keys.OWN - 1);
});
