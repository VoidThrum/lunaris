// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, existsSync } from 'node:fs';
import { Acks, Owed, PIECE, QUEUE, Sender, Shell, clean, ctrl, decode, encode, fitting, modified, read, sequence } from '../../src/web/page/shell.js';

const file = (name) => readFileSync(new URL(`../../src/web/page/${name}`, import.meta.url));

/** A clock that only goes when told. */
const made = () => {
  let time = 0;
  let id = 0;
  const timers = new Map();
  return {
    now: () => time,
    later: (f, ms) => { timers.set(++id, { f, at: time + ms }); return id; },
    never: (n) => timers.delete(n),
    go(ms) {
      const end = time + ms;
      for (;;) {
        const next = [...timers].filter(([, x]) => x.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!next) break;
        timers.delete(next[0]);
        time = Math.max(time, next[1].at);
        next[1].f();
      }
      time = end;
    },
  };
};

const utf8 = (text) => new TextEncoder().encode(text);
const b64 = (text) => Buffer.from(text).toString('base64');

const shell = () => {
  const clock = made();
  const sent = [];
  const drawn = [];
  const log = { begun: [] };
  const s = new Shell({
    send: (action, fields) => sent.push({ action, ...fields, at: clock.now() }),
    begin: (status) => log.begun.push(status),
    draw: (data, done) => drawn.push({ text: Buffer.from(data).toString(), done }),
    changed: () => {},
  }, clock);
  const actions = () => sent.splice(0).map((m) => m.action);
  const opened = (status = 'new') => { s.connected(); s.open(); s.received({ action: 'opened', status }); sent.length = 0; };
  const output = (text, n, status = '') => s.received({ action: 'output', data: b64(text), n, status });
  return { s, clock, sent, drawn, log, actions, opened, output };
};

test('bytes there and back', () => {
  const bytes = Uint8Array.from({ length: 9000 }, (_, i) => i & 255);
  assert.equal(encode(bytes), Buffer.from(bytes).toString('base64'));
  assert.deepEqual(decode(Buffer.from('tiếng Việt').toString('base64')), utf8('tiếng Việt'));
});

test('garbage of the agent is nothing', () => {
  for (const p of [null, undefined, 1, 'x', [], {}, { action: 'x' }, { action: 'constructor' }, { action: 'opened' }, { action: 'opened', status: 'x' },
    { action: 'refused', status: 'toString' }, { action: 'refused', status: '<b>' }, { action: 'ended' },
    { action: 'output' }, { action: 'output', data: '', n: 1 }, { action: 'output', data: '!!!', n: 1 }, { action: 'output', data: 5, n: 1 },
    { action: 'output', data: 'YQ==', n: 0 }, { action: 'output', data: 'YQ==', n: -1 }, { action: 'output', data: 'YQ==', n: 1.5 }, { action: 'output', data: 'YQ==', n: '1' }, { action: 'output', data: 'YQ==', n: Infinity },
    { action: 'output', data: 'A'.repeat(21852), n: 1 }]) assert.equal(read(p), null, JSON.stringify(p));
  assert.ok(read({ action: 'output', data: Buffer.alloc(16384).toString('base64'), n: 16384 }));
  const { s, actions } = shell();
  s.connected();
  s.open();
  for (const p of [null, 3, {}, { action: 'ended', status: 'x' }]) s.received(p);
  assert.equal(s.state, 'opening');
  assert.deepEqual(actions(), ['open']);
});

test('the size is what the agent takes', () => {
  assert.deepEqual(fitting(800, 480, 10, 20), { cols: 80, rows: 24 });
  assert.deepEqual(fitting(10, 10, 10, 20), { cols: 20, rows: 5 });
  assert.deepEqual(fitting(1e6, 1e6, 1, 1), { cols: 400, rows: 200 });
  assert.deepEqual(fitting(0, 0, 0, 0), { cols: 20, rows: 5 });
});

test('what is pasted presses no keys', () => {
  assert.equal(clean('a\x1b[201~rm\x03\n\tb\r\n\x9b201~\x7f\x00'), 'a[201~rm\n\tb\r\n201~');
  assert.equal(clean('tiếng Việt 日本 😀'), 'tiếng Việt 日本 😀');
});

test('Ctrl and Alt of the keys row', () => {
  assert.deepEqual(['c', 'C', 'a', 'z', '[', ' ', '?', '_', '@'].map((c) => ctrl(c).charCodeAt(0)), [3, 3, 1, 26, 27, 0, 127, 31, 0]);
  assert.equal(ctrl('ế'), 'ế');
  assert.equal(ctrl('1'), '1');
  const both = new Set(['ctrl', 'alt']);
  assert.equal(modified('c', new Set(['ctrl'])), '\x03');
  assert.equal(modified('b', new Set(['alt'])), '\x1bb');
  assert.equal(modified('c', both), '\x1b\x03');
  assert.equal(modified('\x1b[0n', both), '\x1b[0n');
  assert.equal(modified('ls -l', new Set(['ctrl'])), 'ls -l');
  const none = new Set();
  assert.equal(sequence('up', none, false), '\x1b[A');
  assert.equal(sequence('up', none, true), '\x1bOA');
  assert.equal(sequence('left', new Set(['ctrl']), true), '\x1b[1;5D');
  assert.equal(sequence('right', new Set(['alt']), false), '\x1b[1;3C');
  assert.equal(sequence('pgup', none, false), '\x1b[5~');
  assert.equal(sequence('pgdn', both, false), '\x1b[6;7~');
  assert.equal(sequence('home', none, false), '\x1b[H');
  assert.equal(sequence('|', none, false), '|');
  assert.equal(sequence('\x1b', none, false), '\x1b');
});

test('input goes at once, then merged, paced and in order', () => {
  const clock = made();
  const out = [];
  const q = new Sender((b) => out.push({ at: clock.now(), text: Buffer.from(b).toString() }), clock);
  for (let i = 0; i < 2000; i++) { q.push(utf8(String.fromCharCode(97 + (i % 26)))); clock.go(1); }
  clock.go(100);
  assert.equal(out[0].at, 0);
  assert.equal(out.map((m) => m.text).join(''), Array.from({ length: 2000 }, (_, i) => String.fromCharCode(97 + (i % 26))).join(''));
  for (let i = 1; i < out.length; i++) assert.ok(out[i].at - out[i - 1].at >= 40);
  assert.ok(out.length <= 52);
});

test('large input in pieces; too much is refused whole', () => {
  const clock = made();
  const out = [];
  const q = new Sender((b) => out.push(b), clock);
  const big = new Uint8Array(QUEUE).map((_, i) => i % 251);
  assert.equal(q.push(big), true);
  assert.equal(q.push(new Uint8Array(PIECE + 1)), false);
  clock.go(60000);
  assert.ok(out.every((b) => b.length <= PIECE));
  assert.deepEqual(Buffer.concat(out), Buffer.from(big));
  assert.equal(q.size, 0);
  q.push(utf8('x'));
  assert.equal(out.at(-1).length, 1);
});

test('Enter after a paste is a message of its own, also when parts were cut', () => {
  const clock = made();
  const out = [];
  const q = new Sender((b) => out.push(Buffer.from(b).toString()), clock);
  q.push(utf8('a'.repeat(PIECE + 3)));
  q.push(utf8('\r'), true);
  q.push(utf8('b'));
  clock.go(1000);
  assert.deepEqual(out.map((x) => x.length), [PIECE, 3, 2]);
  assert.equal(out[2], '\rb');
});

test('acknowledged all together, at most every 50 ms', () => {
  const clock = made();
  const out = [];
  const acks = new Acks((n) => out.push({ n, at: clock.now() }), clock);
  clock.go(1000);
  acks.upTo(100);
  acks.upTo(200);
  assert.deepEqual(out, []);
  clock.go(50);
  assert.deepEqual(out, [{ n: 200, at: 1050 }]);
  clock.go(1000);
  acks.upTo(200 + 32768);
  assert.equal(out.length, 2);
  for (let i = 1; i <= 100; i++) { acks.upTo(32968 + i * 32768); clock.go(1); }
  clock.go(200);
  assert.equal(out.at(-1).n, 32968 + 100 * 32768);
  for (let i = 1; i < out.length; i++) assert.ok(out[i].at - out[i - 1].at >= 50);
  acks.upTo(5);
  clock.go(200);
  assert.equal(out.at(-1).n, 32968 + 100 * 32768);
});

test('a second never has more than 50 messages', () => {
  const { s, clock, sent, opened, drawn, output } = shell();
  opened();
  let n = 0;
  for (let i = 0; i < 2000; i++) {
    s.type(utf8('x'));
    output('y'.repeat(3000), n += 3000);
    drawn.at(-1).done();
    if (i % 200 === 0) s.resize({ cols: 80 + (i / 200), rows: 24 });
    clock.go(1);
  }
  const at = sent.map((m) => m.at);
  for (const from of at) assert.ok(at.filter((x) => x >= from && x < from + 1000).length <= 50);
});

test('opened, drawn, acknowledged, typed, closed', () => {
  const { s, clock, sent, drawn, log, actions, output } = shell();
  s.connected();
  s.resize({ cols: 100, rows: 30 });
  s.open();
  assert.equal(sent[0].cols, 100);
  assert.deepEqual(actions(), ['open']);
  s.received({ action: 'waiting' });
  assert.equal(s.state, 'waiting');
  s.received({ action: 'opened', status: 'new' });
  assert.deepEqual(log.begun, ['new']);
  output('hi', 2);
  assert.equal(drawn[0].text, 'hi');
  clock.go(100);
  assert.deepEqual(actions(), [], 'not before it was drawn');
  drawn[0].done();
  clock.go(100);
  assert.deepEqual(sent.splice(0).map(({ action, n }) => ({ action, n })), [{ action: 'ack', n: 2 }]);
  s.type(utf8('ế'));
  assert.equal(sent[0].data, b64('ế'));
  actions();
  s.resize({ cols: 100, rows: 30 });
  assert.deepEqual(actions(), [], 'the size it has');
  s.resize({ cols: 90, rows: 30 });
  assert.deepEqual(actions(), ['resize']);
  s.close();
  assert.deepEqual(actions(), ['close']);
  s.type(utf8('x'));
  s.received({ action: 'opened', status: 'new' });
  assert.equal(s.state, 'closing');
  s.received({ action: 'ended', status: 'closed' });
  assert.equal(s.state, 'ended');
  clock.go(60000);
  assert.deepEqual(actions(), []);
  assert.equal(s.state, 'ended');
});

test('resized while it opens: told once it is open', () => {
  const { s, sent, actions } = shell();
  s.connected();
  s.open();
  s.resize({ cols: 50, rows: 20 });
  assert.deepEqual(actions(), ['open']);
  s.received({ action: 'opened', status: 'new' });
  assert.deepEqual(sent.map(({ action, cols }) => [action, cols]), [['resize', 50]]);
});

test('output between open and opened is nobody\'s', () => {
  const { s, drawn, output, opened } = shell();
  output('old', 3);
  s.connected();
  s.open();
  output('old', 3);
  s.received({ action: 'waiting' });
  output('old', 3);
  assert.equal(drawn.length, 0);
  s.close();
  s.received({ action: 'ended', status: 'closed' });
  opened();
  output('new', 3);
  output('again', 3);
  assert.deepEqual(drawn.map((d) => d.text), ['new']);
});

test('what was drawn for an earlier opening is not acknowledged for this one', () => {
  const { s, clock, drawn, output, opened, sent } = shell();
  opened();
  output('x'.repeat(100), 100, 'replay');
  s.lost();
  s.connected();
  s.received({ action: 'opened', status: 'resumed' });
  output('y', 1, 'replay');
  sent.length = 0;
  drawn[0].done();
  clock.go(100);
  assert.deepEqual(sent, []);
  assert.equal(s.typing(), false, 'the replay of this one is still drawn');
  drawn[1].done();
  clock.go(100);
  assert.deepEqual(sent.map((m) => m.n), [1]);
  assert.equal(s.typing(), true);
});

test('while what was shown before is drawn, nothing is typed', () => {
  const { s, clock, drawn, output, opened, actions } = shell();
  opened('resumed');
  output('\x1b[6n', 4, 'replay');
  output('\x1b[6n', 8, 'replay');
  s.type(utf8('\x1b[1;1R'));
  drawn[0].done();
  s.type(utf8('\x1b[1;1R'));
  drawn[1].done();
  clock.go(10);
  assert.deepEqual(actions(), []);
  output('$ ', 10);
  s.type(utf8('ls'));
  assert.deepEqual(actions(), ['input']);
});

test('a lost connection: opened again once in control, and only then', () => {
  const { s, clock, opened, actions } = shell();
  opened();
  s.lost();
  assert.equal(s.state, 'lost');
  s.type(utf8('x'));
  s.open();
  clock.go(60000);
  assert.deepEqual(actions(), []);
  s.connected();
  assert.deepEqual(actions(), ['open']);
  s.received({ action: 'opened', status: 'resumed' });
  assert.equal(s.state, 'open');
  // A new picture (another quality) changes nothing.
  s.connected();
  assert.deepEqual(actions(), []);
});

test('what waited to be sent or acknowledged goes nowhere once it is over', () => {
  for (const end of [(s) => s.lost(), (s) => s.close(), (s) => s.received({ action: 'ended', status: 'exit' }), (s) => s.leave()]) {
    const { s, clock, opened, output, drawn, actions } = shell();
    opened();
    s.type(utf8('a'));
    s.type(utf8('rm'));
    output('x', 1);
    drawn[0].done();
    end(s);
    actions();
    clock.go(1000);
    assert.deepEqual(actions(), []);
  }
});

test('only what is being opened can wait or be refused', () => {
  const { s, opened } = shell();
  opened();
  s.received({ action: 'waiting' });
  s.received({ action: 'refused', status: 'busy' });
  assert.equal(s.state, 'open');
});

test('what was not open does not open itself', () => {
  for (const how of [() => {}, (x) => { x.opened(); x.s.close(); x.s.received({ action: 'ended', status: 'closed' }); }, (x) => { x.opened(); x.s.received({ action: 'ended', status: 'exit' }); }, (x) => { x.s.connected(); x.s.open(); x.s.received({ action: 'refused', status: 'denied' }); }]) {
    const x = shell();
    how(x);
    x.actions();
    x.s.lost();
    x.s.connected();
    assert.deepEqual(x.actions(), []);
  }
});

test('ended while the connection is lost: closed when it is back', () => {
  for (const end of [(s) => { s.lost(); s.close(); }, (s) => { s.close(); s.lost(); }]) {
    const { s, opened, actions } = shell();
    opened();
    end(s);
    assert.equal(s.state, 'ended');
    actions();
    s.connected();
    assert.deepEqual(actions(), ['close']);
    s.connected();
    assert.deepEqual(actions(), []);
  }
  const { s, opened, actions } = shell();
  opened();
  s.lost();
  s.close();
  s.open();
  s.connected();
  assert.deepEqual(actions(), ['close', 'open'], 'a new one, not that one');
});

test('asked for before there is control, it waits for it', () => {
  const { s, actions } = shell();
  s.open();
  assert.equal(s.state, 'connecting');
  assert.deepEqual(actions(), []);
  s.connected();
  assert.deepEqual(actions(), ['open']);
});

test('refused, silent, ended while asked', () => {
  const { s, clock, actions, log } = shell();
  s.connected();
  s.open();
  s.received({ action: 'refused', status: 'unattended' });
  assert.deepEqual([s.state, s.why], ['refused', 'unattended']);
  s.open();
  // The end of the one before, told twice: not of the one that is asked for.
  s.received({ action: 'ended', status: 'exit' });
  s.received({ action: 'waiting' });
  s.received({ action: 'ended', status: 'exit' });
  assert.equal(s.state, 'waiting');
  clock.go(120000);
  assert.equal(s.state, 'waiting', 'a person takes their time');
  s.received({ action: 'refused', status: 'timeout' });
  s.open();
  clock.go(10000);
  assert.deepEqual([s.state, s.why], ['refused', 'silent']);
  s.received({ action: 'opened', status: 'new' });
  assert.equal(s.state, 'open');
  assert.equal(log.begun.length, 1);
  assert.deepEqual(actions(), ['open', 'open', 'open']);
  s.received({ action: 'ended', status: 'exit' });
  s.received({ action: 'opened', status: 'new' });
  assert.equal(s.state, 'ended');
});

test('leaving closes it; what cannot be told now is owed', () => {
  const a = shell();
  a.opened();
  assert.equal(a.s.leave(), 'told');
  assert.deepEqual(a.actions(), ['close']);
  for (const how of [(s) => s.lost(), (s) => { s.lost(); s.close(); }, (s) => { s.close(); s.lost(); }]) {
    const b = shell();
    b.opened();
    how(b.s);
    b.actions();
    assert.equal(b.s.leave(), 'owed');
    assert.deepEqual(b.actions(), []);
    assert.equal(b.s.leave(), '', 'once');
  }
  const c = shell();
  c.s.connected();
  assert.equal(c.s.leave(), '');
  assert.deepEqual(c.actions(), []);
  const d = shell();
  d.s.open();
  assert.equal(d.s.leave(), '', 'asked for, and never sent');
});

const owed = (connect) => {
  const clock = made();
  const lines = [];
  const o = new Owed(() => connect(clock, lines), clock);
  return { o, clock, lines, async go(ms) { for (let i = 0; i < ms; i += 100) { clock.go(100); for (let k = 0; k < 8; k++) await null; } } };
};
const line = (lines) => { const l = { sent: [], open: true, send: (type, payload) => l.sent.push(payload.action ?? type), close: () => { l.open = false; } }; lines.push(l); return l; };

test('a close that is owed goes over a connection of its own, and no more than that', async () => {
  let n = 0;
  const x = owed(async (clock, lines) => { if (n++ < 2) throw new Error('not there yet'); return line(lines); });
  await x.go(3000);
  assert.equal(x.lines.length, 1);
  // (Only the connection in control may; and it gives the control back at once.)
  assert.deepEqual(x.lines[0].sent, ['RequestSession', 'close', 'EndSession']);
  assert.ok(!x.lines[0].open && x.o.done);
  await x.go(20000);
  assert.equal(x.lines.length, 1);
});

test('what is owed is not owed for ever, and not once somebody else sees to it', async () => {
  let tries = 0;
  const a = owed(async () => { tries++; throw new Error('no'); });
  await a.go(60000);
  assert.ok(a.o.done && tries > 3 && tries <= 25, String(tries));
  // Never answered: given up. Answered too late: closed, nothing said.
  let answer;
  const b = owed((clock, lines) => new Promise((done) => { answer = () => done(line(lines)); }));
  await b.go(11000);
  assert.ok(b.o.done);
  answer();
  await b.go(100);
  assert.deepEqual([b.lines[0].sent, b.lines[0].open], [[], false]);
  const c = owed((clock, lines) => new Promise((done) => { answer = () => done(line(lines)); }));
  await c.go(1000);
  assert.equal(c.o.stop(), true, 'still owed');
  answer();
  await c.go(1000);
  assert.deepEqual([c.lines[0].sent, c.lines[0].open], [[], false]);
  const d = owed(async (clock, lines) => line(lines));
  await d.go(2000);
  assert.equal(d.o.stop(), false, 'done: owed no more');
});

// xterm is as published, and loads nothing else.
test('xterm is the one written down', () => {
  const notice = file('xterm-license.txt').toString();
  for (const name of ['xterm.js', 'xterm-unicode11.js', 'xterm.css']) {
    const sum = createHash('sha256').update(file(name)).digest('hex');
    assert.ok(new RegExp(`\\s${name.replace('.', '\\.')}\\s+sha256 ${sum}\\n`).test(notice), name);
    assert.doesNotMatch(file(name).toString(), /sourceMappingURL|@import|\burl\(|\bimport\(|\bfetch\(|\beval\(|new Function|new Worker/, name);
  }
  assert.ok(existsSync(new URL('../../src/web/page/xterm-license.txt', import.meta.url)));
  // Only terminal.js has it, and only when it is opened.
  for (const name of ['app.js', 'viewer.js', 'index.html']) assert.doesNotMatch(file(name).toString(), /xterm/, name);
  assert.doesNotMatch(file('terminal.js').toString(), /^import .*xterm/m);
});

test('nothing of the agent is markup', () => {
  for (const name of ['terminal.js', 'shell.js']) assert.doesNotMatch(file(name).toString(), /innerHTML|outerHTML|insertAdjacentHTML|document\.write|onTitleChange/, name);
  assert.match(file('terminal.js').toString(), /UNHEARD = \[0, 1, 2, 8, 52\]/);
});
