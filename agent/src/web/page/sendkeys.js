// The keys and combinations of the menu "Send keys": what there is, in which
// order they are pressed and let go, and the person's own ones. No DOM here:
// tested with node.

/** Pressed in this order. The second is the modifier's bit in a packet. */
export const MODIFIERS = { ctrl: [0xA2, 2, 'Ctrl'], alt: [0xA4, 4, 'Alt'], shift: [0xA0, 1, 'Shift'], meta: [0x5B, 8, 'Win'] };
const ORDER = Object.keys(MODIFIERS);

const letters = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'].map((c) => [c, c.charCodeAt(0)]);
const digits = [...'0123456789'].map((c) => [c, c.charCodeAt(0)]);
const functions = Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, 0x70 + i]);
/** Every key there is here: those the computer really presses (keys.rs and
 *  bridge.rs; the media keys play, next and previous are not among them). */
export const KEYS = new Map([
  ...letters, ...digits, ...functions,
  ['Esc', 0x1B], ['Tab', 0x09], ['Enter', 0x0D], ['Space', 0x20], ['Backspace', 0x08], ['Delete', 0x2E], ['Insert', 0x2D],
  ['Home', 0x24], ['End', 0x23], ['PgUp', 0x21], ['PgDn', 0x22], ['←', 0x25], ['↑', 0x26], ['→', 0x27], ['↓', 0x28],
  ['Print Screen', 0x2C], ['Pause', 0x13], ['Menu', 0x5D], ['Caps Lock', 0x14], ['Num Lock', 0x90], ['Scroll Lock', 0x91],
  ['Mute', 0xAD], ['Vol −', 0xAE], ['Vol +', 0xAF],
  [';', 0xBA], ['=', 0xBB], [',', 0xBC], ['-', 0xBD], ['.', 0xBE], ['/', 0xBF], ['`', 0xC0], ['[', 0xDB], ['\\', 0xDC], [']', 0xDD], ["'", 0xDE],
]);
const NAMES = new Map([...KEYS].map(([name, vk]) => [vk, name]));

/** A combination: {mods, vk}. `vk` null: the modifier by itself (Win). */
export const combo = (mods, vk) => ({ mods: ORDER.filter((m) => mods.includes(m)), vk });
/** 'Ctrl+Alt+F1', as written. */
export const named = (text) => {
  const parts = text.split('+');
  const mods = parts.map((p) => ORDER.find((m) => MODIFIERS[m][2] === p));
  const key = mods.at(-1) ? null : KEYS.get(parts.at(-1));
  if (key === undefined || mods.slice(0, -1).includes(undefined)) throw new Error(text);
  return combo(mods.filter(Boolean), key);
};
export const label = ({ mods, vk }) => [...mods.map((m) => MODIFIERS[m][2]), ...(vk === null ? [] : [NAMES.get(vk)])].join('+');

/** [virtual key, down, modifiers]: pressed in order, let go in reverse. */
export const strokes = ({ mods, vk }) => {
  const keys = mods.map((m) => MODIFIERS[m]);
  const bits = keys.reduce((all, k) => all | k[1], 0);
  return [
    ...keys.map(([key], i) => [key, true, keys.slice(0, i + 1).reduce((all, k) => all | k[1], 0)]),
    ...(vk === null ? [] : [[vk, true, bits], [vk, false, bits]]),
    ...keys.map(([key], i) => [key, false, keys.slice(0, i).reduce((all, k) => all | k[1], 0)]).reverse(),
  ];
};

const SURE = new Set(['Alt+F4', 'Win+L', 'Ctrl+W', 'Ctrl+F4', 'Ctrl+Q', 'Ctrl+Alt+L', 'Ctrl+Alt+Delete', 'Ctrl+Alt+Backspace']);
/** Closes, locks or goes away from something: asked about once more. */
export const risky = (c) => SURE.has(label(c)) || (c.mods.includes('ctrl') && c.mods.includes('alt') && c.vk >= 0x70 && c.vk <= 0x7B);

const list = (text) => text.split(' ').map((name) => named(name.replaceAll('_', ' ')));
/** Groups of them, as shown. `os`: 'windows', 'linux', or not known. */
export const groups = (os) => [
  ['common', list('Ctrl+Alt+Delete Alt+Tab Alt+F4 Esc Tab Enter Space Backspace Delete')],
  ['windows', list('Win Win+D Win+L Win+R Win+E Ctrl+Shift+Esc')],
  ['edit', list('Ctrl+C Ctrl+X Ctrl+V Ctrl+Z Ctrl+A Ctrl+S Ctrl+F Ctrl+W Ctrl+T')],
  ...(os === 'windows' ? [] : [['linux', list('Ctrl+Alt+T Ctrl+Alt+L Alt+F2 Ctrl+Alt+F1 Ctrl+Alt+F2 Ctrl+Alt+F3 Ctrl+Alt+F4 Ctrl+Alt+F5 Ctrl+Alt+F6 Ctrl+Alt+F7')]]),
  ['functions', list(functions.map(([name]) => name).join(' '))],
  ['others', list('Insert Home End PgUp PgDn ← ↑ ↓ → Print_Screen Pause Menu Caps_Lock Num_Lock Scroll_Lock')],
  ['sound', [0xAD, 0xAE, 0xAF].map((vk) => combo([], vk))],
];

const TYPED = { ' ': 0x20, ':': 0xBA, '+': 0xBB, '<': 0xBC, _: 0xBD, '>': 0xBE, '?': 0xBF, '~': 0xC0, '{': 0xDB, '|': 0xDC, '}': 0xDD, '"': 0xDE };
/** The key a typed character is on, or null. */
export const ofCharacter = (c) => {
  const key = /^[a-z]$/i.test(c) ? c.toUpperCase() : c;
  return (key.length === 1 ? KEYS.get(key) ?? TYPED[key] : undefined) ?? null;
};
/** Whether the key is in the list here (a keyboard has others). */
export const isKey = (vk) => NAMES.has(vk);

// ---- The person's own ----

export const OWN = 8;
const same = (a, b) => label(a) === label(b);
/** What was kept, if that is what it is: whatever else, is left out. */
export const readOwn = (text) => {
  let all;
  try { all = JSON.parse(text); } catch { return []; }
  if (typeof text !== 'string' || text.length > 2000 || !Array.isArray(all)) return [];
  const out = [];
  for (const one of all) {
    const good = one && Array.isArray(one.mods) && one.mods.length <= ORDER.length && one.mods.every((m) => ORDER.includes(m))
      && (isKey(one.vk) || (one.vk === null && one.mods.length > 0));
    const c = good && combo(one.mods, one.vk);
    if (c && out.length < OWN && !out.some((o) => same(o, c))) out.push(c);
  }
  return out;
};
/** With one more; null when there is no room. */
export const withOwn = (own, c) => {
  if (own.some((o) => same(o, c))) return own;
  return own.length < OWN ? [...own, c] : null;
};
export const withoutOwn = (own, c) => own.filter((o) => !same(o, c));
