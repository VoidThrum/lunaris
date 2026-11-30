// node --test agent/tests/page/
// What a program prints must not hold the page up: the real xterm, with
// everything it counts asked for as often as it can be.
import test from 'node:test';
import assert from 'node:assert/strict';
import { guard, Strings, STRING, SLICE } from '../../src/web/page/guard.js';
import { Unicode11Addon } from '../../src/web/page/xterm-unicode11.js';
import { Terminal } from '../../src/web/page/xterm.js';

const LEN = 16 * 1024;
const utf8 = (text) => new TextEncoder().encode(text);
const latin = (bytes) => Buffer.from(bytes).toString('latin1');

/** A terminal, guarded or as published. `held`: the longest time without a
 *  turn for anything else. */
const made = (size = { cols: 400, rows: 200 }, guarded = true) => {
  const term = new Terminal({ allowProposedApi: true, scrollback: 5000, ...size, logLevel: 'off' });
  const answers = [];
  term.onData((d) => answers.push(d));
  const away = guarded ? guard(term) : null;
  // (As terminal.js does: a link makes every character after it slow.)
  if (guarded) for (const id of [0, 1, 2, 8, 52]) term.parser.registerOscHandler(id, () => true);
  const strings = new Strings();
  const write = (data) => new Promise((done) => {
    const bytes = typeof data === 'string' ? utf8(data) : data;
    term.write(guarded ? strings.take(bytes) : bytes, done);
  });
  const text = () => {
    const out = [];
    for (let i = 0; i < term.buffer.active.length; i++) out.push(term.buffer.active.getLine(i).translateToString(true));
    return JSON.stringify([out, term.buffer.active.cursorX, term.buffer.active.cursorY, term.buffer.active.type]);
  };
  return { term, write, text, answers, away };
};
const held = async (work) => {
  let last = performance.now();
  let most = 0;
  let on = true;
  const beat = () => { const now = performance.now(); most = Math.max(most, now - last); last = now; if (on) setImmediate(beat); };
  setImmediate(beat);
  await work();
  on = false;
  return Math.max(most, performance.now() - last);
};

const FINALS = Array.from({ length: 0x7f - 0x40 }, (_, i) => String.fromCharCode(0x40 + i));
const LIMIT = 400; // ms; several times what it takes (SLICE), for slow machines

test('no sequence holds the page up, however large its counts', { timeout: 300000 }, async () => {
  const x = made();
  await x.write('line\r\n'.repeat(6000));
  const slow = [];
  const cases = [];
  // (FULL=1: also the ones xterm does nothing for.)
  for (const final of FINALS) {
    for (const prefix of process.env.FULL ? ['', '?', '>', '<', '='] : ['', '?']) {
      for (const between of process.env.FULL ? ['', ' ', '!', '"', '$', "'", '#', '*', '+'] : ['', ' ', "'"]) {
        for (const n of ['2147483647', Array(40).fill('2147483647').join(';')]) cases.push(`\x1b[${prefix}${n}${between}${final}`);
      }
    }
  }
  for (const sequence of cases) {
    const time = await held(() => x.write(`\x1b[2;199r\x1b[5;5HA${sequence}`));
    if (time > LIMIT) slow.push([JSON.stringify(sequence.slice(0, 30)), Math.round(time)]);
  }
  assert.deepEqual(slow, []);
  x.term.dispose();
});

test('nor 16 KiB of them', { timeout: 300000 }, async () => {
  const x = made({ cols: 200, rows: 60 });
  await x.write('line\r\n'.repeat(6000));
  const slow = [];
  const all = [...(process.env.FULL ? FINALS.flatMap((f) => ['', '?'].flatMap((p) => ['', ' ', "'"].flatMap((i) => [`\x1b[${p}${i}${f}`, `\x1b[${p}9999${i}${f}`]))) : []),
    ..."@PXIZLMSTbAHm".split('').map((f) => `\x1b[9999${f}`), "\x1b[9999'}", "\x1b[9999'~", '\x1b[9999 @', '\x1b[9999 A', '\x1b[J', '\x1b[?2J', '\x1b[K',
    '\x1bc', '\x1b#8', '\x1bM', '\x1bD', '\x1bE', '\n', '\t', '\x1b[?1049h\x1b[?1049l', '\x1b[?47h\x1b[?47l', '\x1b[2;199r\x1b[99S', '\x1b[H\x1b[99L',
    '\x1b]4;1;#fff\x07', '\x1b]10;#fff\x07', '\x1b]104\x07', '\x1b]4;1;?\x07', '\x1bP$qm\x1b\\', '\x1b]8;;x\x07', 'é', '́', '漢\x1b[9999b', '👍', '\x1b[38;2;1;2;3m'];
  for (const one of all) {
    const time = await held(() => x.write(`\x1b[r\x1b[HA${one.repeat(Math.ceil(LEN / utf8(one).length))}`));
    if (time > LIMIT) slow.push([JSON.stringify(one), Math.round(time)]);
  }
  assert.deepEqual(slow, []);
  x.term.dispose();
});

test('one character with a great many marks on it, repeated', async () => {
  const x = made();
  const time = await held(() => x.write(`A${'́'.repeat(8000)}${'\x1b[2147483647b'.repeat(100)}`));
  assert.ok(time < LIMIT, String(time));
  await x.write(`\x1bc\x1b[2J\x1b[He${'\u0301'.repeat(50)}`);
  for (let i = 0; i < 20; i++) await x.write('\u0301'.repeat(8000));
  await x.write('x\u0301\u0323');
  const cell = (n) => x.term.buffer.active.getLine(0).getCell(n).getChars();
  assert.deepEqual([cell(0).length, cell(1)], [33, 'x\u0301\u0323']);
  x.term.dispose();
});

test('no cell comes to hold more than a few marks, whatever the way', async () => {
  const most = (term) => {
    let n = 0;
    for (let y = 0; y < term.buffer.active.length; y++) {
      const line = term.buffer.active.getLine(y);
      for (let x = 0; x < line.length; x++) n = Math.max(n, line.getCell(x).getChars().length);
    }
    return n;
  };
  const fresh = () => {
    const x = made({ cols: 20, rows: 5 });
    x.term.loadAddon(new Unicode11Addon());
    x.term.unicode.activeVersion = '11';
    return x;
  };
  const whole = fresh();
  const time = await held(async () => { for (let i = 0; i < 125; i++) await whole.write('\u0300'.repeat(8000)); });
  assert.ok(most(whole.term) <= 33 && time < LIMIT, `${most(whole.term)} ${time}`);
  const pieces = ['\u0300', 'e\u0300', 'e', '漢', '漢\u0300', '👍', '\u{1d165}', '\x1b[b', '\x1b[0b', '\x1b[1b', '\x1b[2b', '\x1b[50b', '\x1b[D', '\x1b[H', '\b', '\r', '\n', '\x1b[?7l', '\x1b[?7h', '\x1b[20G', '\x1b[4h', '\x1b[4l', '\u200d', '\ufe0f'];
  const every = pieces.flatMap((a) => pieces.flatMap((b) => [a + b, ...['\x1b[b', '\x1b[0b', '\x1b[1b', '\u0300'].map((c) => a + b + c)]));
  const x = fresh();
  for (const one of every) {
    await x.write(`\x1bc${one.repeat(300)}`);
    assert.ok(most(x.term) <= 66, `${JSON.stringify(one)} ${most(x.term)}`);
  }
  // A wide character that does not fit is dropped: the marks after it go on to
  // the cell before.
  for (const base of ['漢', '👍', '\uff21']) {
    const z = fresh();
    for (let i = 0; i < 10; i++) await z.write(`\x1b[?7l\x1b[999G${`${base}${'\u0300'.repeat(32)}`.repeat(100)}`);
    assert.ok(most(z.term) <= 66, `${base} ${most(z.term)}`);
    await z.write(`\x1b[?7l\x1b[999G${`${base}${'\u0300'.repeat(32)}\x1b[b\x1b[999G`.repeat(100)}`);
    assert.ok(most(z.term) <= 66, `${base} ${most(z.term)}`);
  }
  // One that is too full already (put there past the guard) is not repeated.
  for (const n of ['', '0', '1', '5']) {
    const y = fresh();
    await y.write('a');
    y.term._core.buffer.lines.get(0)._combined[0] = `a${'\u0300'.repeat(100)}`;
    y.term._core.buffer.lines.get(0)._data[0] |= 0x200000;
    await y.write(`\x1b[${n}b`);
    assert.equal(y.term.buffer.active.cursorX, 1, n);
  }
});

test('long strings: cut, and what follows is shown', async () => {
  for (const [start, end] of [['\x1b]0;', '\x07'], ['\x1b]4;', '\x1b\\'], ['\x1b]10;', '\u009c'], ['\u009d52;c;', '\x07'], ['\x1bP$q', '\x1b\\'], ['\x1b_', '\x1b\\'], ['\x1b^', '\u009c'], ['\x1bX', '\x18'], ['\u0090', '\u009c']]) {
    const x = made({ cols: 80, rows: 24 });
    const strings = new Strings();
    const all = [start, 'x'.repeat(3 * 1024 * 1024), end, 'after'].join('');
    const bytes = utf8(all);
    let passed = 0;
    for (let i = 0; i < bytes.length; i += LEN) passed += strings.take(bytes.subarray(i, i + LEN)).length;
    assert.ok(passed < STRING + 100, `${JSON.stringify(start)}: ${passed}`);
    const time = await held(() => x.write(all));
    assert.ok(time < LIMIT, `${JSON.stringify(start)} ${time}`);
    assert.equal(x.term.buffer.active.getLine(0).translateToString(true), 'after', JSON.stringify(start));
    x.term.dispose();
  }
  const x = made();
  const time = await held(() => x.write(`\x1b]4;${'1;#fff;'.repeat(STRING / 8)}\x07`));
  assert.ok(time < LIMIT, String(time));
  x.term.dispose();
});

test('a few colours at once are set, a great many are not', async () => {
  const x = made({ cols: 80, rows: 24 });
  let set = 0;
  x.term._core._inputHandler.onColor((all) => { set += all.length; });
  await x.write(`\x1b]4;${'1;#fff;'.repeat(255)}1;#fff\x07`);
  assert.equal(set, 256);
  await x.write(`\x1b]4;${'1;#fff;'.repeat(256)}1;#fff\x07`);
  assert.equal(set, 256);
  x.term.dispose();
});

test('a string that is not too long passes as it came, cut anywhere', () => {
  const all = utf8('ế\x1b]8;;http://x\x07link\x1b]8;;\x1b\\ \x1bPabc\x1b\\ \u009dtitle\u009c \x1b[31m漢\xc2');
  for (let cut = 0; cut <= all.length; cut++) {
    const s = new Strings();
    assert.equal(latin(s.take(all.subarray(0, cut))) + latin(s.take(all.subarray(cut))), latin(all));
  }
});

test('the filter and xterm agree on where a string is', async () => {
  // Every way into one that xterm takes: none may collect more than STRING.
  for (const start of ['\x1b]', '\x1b\n]', '\x1b\x7f]', '\x1b﻿]', '\u009d', '\x1b[1\x1b]', '\x1b[1\u009d', '\x1bP1\u009d', '\x1b]1;\u009d', '\x1b]1;\x1b]', '\x1b_a\x1b]', '\u0090\x1b]']) {
    const s = new Strings();
    const out = s.take(utf8(`${start}4;${'x'.repeat(STRING * 2)}`));
    assert.ok(out.length < STRING + 50 && out.includes(0x18), JSON.stringify(start));
  }
});

test('what programs really print comes out as without any of this', async () => {
  const pieces = ['text ', 'Tiếng Việt ', '漢字', '\r\n', '\n', '\t', '\x1b[3A', '\x1b[2B', '\x1b[7C', '\x1b[4D', '\x1b[2E', '\x1b[F', '\x1b[9G', '\x1b[5;9H', '\x1b[2I', '\x1b[J', '\x1b[H\x1b[1J', '\x1b[2J', '\x1b[K', '\x1b[1K', '\x1b[3L', '\x1b[2M',
    '\x1b[4P', '\x1b[3@', '\x1b[2S', '\x1b[2T', '\x1b[5X', '\x1b[Z', '\x1b[6`', '\x1b[2a', 'ab\x1b[12b', '漢\x1b[3b', '\x1b[4d', '\x1b[2e', '\x1b[3;7f', '\x1b[g', '\x1bH', '\x1b[2;9r', '\x1b[r', '\x1b[?6h', '\x1b[?6l', '\x1b[?7l', '\x1b[?7h', '\x1b[4h', '\x1b[4l',
    '\x1b[s', '\x1b[u', '\x1b7', '\x1b8', '\x1bD', '\x1bE', '\x1bM', '\x1b[31;1m', '\x1b[m', '\x1b[?1049h', '\x1b[?1049l', '\x1b[?25l', '\x1b(0', '\x1b(B', '\x1b[2\'}', '\x1b[2\'~', '\x1b[1 @', '\x1b[1 A', '\x1b]0;t\x07', '\x1b[!p', '\x1b[6n', '\x1b[c', '\x1b#8', '\x1bc',
    '\x1b[24S', '\x1b[80@', '\x1b[0L', '\x1b[;3M', '\x1b[999B', '\x1b[999C', '\x1b[999X', '\x1b[999P', '\x1b[999L', '\x1b[H\x1b[999M', '\x1b[999@'];
  let seed = 7;
  const random = (n) => { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return (seed >> 8) % n; };
  for (let round = 0; round < 60; round++) {
    const a = made({ cols: 80, rows: 24 });
    const b = made({ cols: 80, rows: 24 }, false);
    let all = '';
    for (let i = 0; i < 150; i++) all += pieces[random(pieces.length)];
    await a.write(all);
    await b.write(all);
    assert.equal(a.text(), b.text(), JSON.stringify(all));
    assert.deepEqual(a.answers, b.answers);
    a.term.dispose();
    b.term.dispose();
  }
});

test('what xterm fails at does not stop it', async () => {
  // (It did: erasing up to the last cell of a full screen, 6.0.0.)
  const x = made({ cols: 20, rows: 5 });
  await x.write('\x1b[?1049h\x1b[5;20Hx\x1b[1Jafter');
  assert.match(x.text(), /after/);
  // Anything else: that message is lost, the next one is not.
  const { _inputHandler } = x.term._core;
  const was = _inputHandler.cursorUp;
  _inputHandler.cursorUp = () => { throw new Error('x'); };
  await x.write('\x1b[A');
  _inputHandler.cursorUp = () => { x.hit = true; return true; };
  await x.write('\x1b[A');
  assert.ok(x.hit);
  _inputHandler.cursorUp = was;
  await x.write('\x1b[H\x1b[Jstill here');
  assert.match(x.text(), /still here/);
  x.term.dispose();
});

test('counts past the screen do what the whole screen does', async () => {
  for (const [n, f] of [['2147483647', 'S'], ['2147483647', 'T'], ['2147483647', 'L'], ['2147483647', 'M'], ['2147483647', '@'], ['2147483647', 'P'], ['2147483647', 'X'], ['2147483647', 'I'], ['2147483647', 'Z'], ['2147483647', "'}"], ['2147483647', "'~"], ['2147483647', ' @'], ['2147483647', ' A']]) {
    const a = made({ cols: 40, rows: 10 });
    const b = made({ cols: 40, rows: 10 }, false);
    const before = Array.from({ length: 30 }, (_, i) => `line ${i} abcdefghijklmnop`).join('\r\n') + '\x1b[4;9H';
    await a.write(`${before}\x1b[${n}${f}`);
    await b.write(`${before}\x1b[500${f}`);
    assert.equal(a.text(), b.text(), f);
  }
});

test('once it is thrown away nothing goes on', async () => {
  const x = made();
  x.term.write(utf8('\x1b[99S'.repeat(3000)));
  await new Promise((r) => setTimeout(r, SLICE * 4));
  x.away();
  x.term.dispose();
  const time = await held(() => new Promise((r) => setTimeout(r, 300)));
  assert.ok(time < LIMIT, String(time));
});
