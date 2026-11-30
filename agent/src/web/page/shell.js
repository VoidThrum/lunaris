// The terminal's side of the wire: what is sent, how fast, and what of the
// agent's is taken (docs/superpowers/specs, "terminal"). No DOM here: tested
// with node.

/** The agent's limits: 8 KiB of input in a message, 50 messages a second.
 *  Input takes 25 of them, acknowledgements 20, resizing 5 at most. */
export const PIECE = 8192;
export const PAUSE = 40;
export const QUEUE = 1024 * 1024;
export const ACK_BYTES = 32 * 1024;
export const ACK_PAUSE = 50;
export const RESIZE_PAUSE = 200;
const OUTPUT = 16 * 1024;
/** The agent says nothing to `open` (it knows no terminal), or to `close`. */
const SILENCE = 10000;
const CLOSING = 3000;

const REFUSED = ['off', 'denied', 'timeout', 'unattended', 'busy', 'unavailable'];

export const encode = (bytes) => {
  let text = '';
  for (let i = 0; i < bytes.length; i += 4096) text += String.fromCharCode(...bytes.subarray(i, i + 4096));
  return btoa(text);
};

/** null for what is no base64, is empty, or is longer than output may be. */
export const decode = (text) => {
  if (typeof text !== 'string' || !text || text.length > Math.ceil(OUTPUT / 3) * 4) return null;
  try { return Uint8Array.from(atob(text), (c) => c.charCodeAt(0)); } catch { return null; }
};

/** A message of the agent: only what is known, else null. */
export const read = (p) => {
  if (!p || typeof p !== 'object') return null;
  const { action, status } = p;
  if (action === 'waiting') return { action };
  if (action === 'opened') return status === 'new' || status === 'resumed' ? { action, status } : null;
  if (action === 'refused') return REFUSED.includes(status) ? { action, status } : null;
  if (action === 'ended') return status === 'exit' || status === 'closed' ? { action, status } : null;
  if (action !== 'output' || !Number.isSafeInteger(p.n) || p.n <= 0) return null;
  const data = decode(p.data);
  return data ? { action, data, n: p.n, replay: status === 'replay' } : null;
};

const clamp = (n, low, high) => Math.max(low, Math.min(high, Math.floor(n) || low));
/** As many characters as fit there, within what the agent takes. */
export const fitting = (width, height, cellWidth, cellHeight) => ({
  cols: clamp(width / cellWidth, 20, 400), rows: clamp(height / cellHeight, 5, 200),
});

/** Pasted text cannot end the brackets it is pasted in, or press keys. */
export const clean = (text) => text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, '');

/** What Ctrl makes of a character, or the character. */
export const ctrl = (c) => {
  if (c === ' ') return '\x00';
  if (c === '?') return '\x7f';
  return /^[a-z@[\\\]^_]$/i.test(c) ? String.fromCharCode(c.toUpperCase().charCodeAt(0) & 0x1f) : c;
};

/** Ctrl and Alt of the keys row on one typed character. Anything longer (a
 *  paste, an answer of the terminal) is not what a finger typed. */
export const modified = (text, mods) => {
  if ([...text].length !== 1) return text;
  const c = mods.has('ctrl') ? ctrl(text) : text;
  return mods.has('alt') ? `\x1b${c}` : c;
};

const LETTERS = { up: 'A', down: 'B', right: 'C', left: 'D', home: 'H', end: 'F' };
const NUMBERS = { pgup: 5, pgdn: 6 };
/** What a key of the keys row sends. `app`: application cursor keys are on. */
export const sequence = (key, mods, app) => {
  const m = 1 + (mods.has('alt') ? 2 : 0) + (mods.has('ctrl') ? 4 : 0);
  const letter = LETTERS[key];
  if (letter) return m > 1 ? `\x1b[1;${m}${letter}` : `\x1b${app ? 'O' : '['}${letter}`;
  if (NUMBERS[key]) return m > 1 ? `\x1b[${NUMBERS[key]};${m}~` : `\x1b[${NUMBERS[key]}~`;
  return modified(key, mods);
};

const CLOCK = { now: () => performance.now(), later: (f, ms) => setTimeout(f, ms), never: (id) => clearTimeout(id) };

/** Input, in order: merged, at most PIECE in a message, a message in PAUSE. */
export class Sender {
  constructor(send, clock = CLOCK) {
    this.send = send;
    this.clock = clock;
    this.last = -Infinity;
    this.clear();
  }

  clear() {
    this.clock.never(this.timer);
    this.timer = null;
    this.parts = [];
    this.size = 0;
  }

  /** False when it does not fit: then nothing of it is sent. `apart`: begins
   *  a message of its own (Enter after a paste is no line of that paste). */
  push(bytes, apart = false) {
    if (!bytes.length) return true;
    if (this.size + bytes.length > QUEUE) return false;
    this.parts.push({ bytes, apart });
    this.size += bytes.length;
    this.pump();
    return true;
  }

  pump() {
    if (this.timer !== null || !this.size) return;
    const wait = this.last + PAUSE - this.clock.now();
    if (wait <= 0) { this.last = this.clock.now(); this.send(this.take()); }
    if (this.size) this.timer = this.clock.later(() => { this.timer = null; this.pump(); }, wait > 0 ? wait : PAUSE);
  }

  take() {
    const out = new Uint8Array(Math.min(PIECE, this.size));
    let n = 0;
    while (this.parts.length && n < out.length) {
      const part = this.parts[0];
      if (part.apart && n) break;
      const bytes = part.bytes.subarray(0, out.length - n);
      out.set(bytes, n);
      n += bytes.length;
      if (bytes.length === part.bytes.length) this.parts.shift();
      else this.parts[0] = { bytes: part.bytes.subarray(bytes.length), apart: false };
    }
    this.size -= n;
    return out.subarray(0, n);
  }
}

/** Bytes drawn, all together: said every ACK_BYTES, or ACK_PAUSE later. */
export class Acks {
  constructor(send, clock = CLOCK) {
    this.send = send;
    this.clock = clock;
    this.last = -Infinity;
    this.clear();
  }

  clear() {
    this.clock.never(this.timer);
    this.timer = null;
    this.drawn = 0;
    this.said = 0;
  }

  upTo(n) {
    if (n <= this.drawn) return;
    this.drawn = n;
    const wait = this.last + ACK_PAUSE - this.clock.now();
    if (this.drawn - this.said >= ACK_BYTES && wait <= 0) this.say();
    else this.timer ??= this.clock.later(() => this.say(), Math.max(wait, ACK_PAUSE));
  }

  say() {
    this.clock.never(this.timer);
    this.timer = null;
    this.last = this.clock.now();
    this.said = this.drawn;
    this.send(this.drawn);
  }
}

/** One shell of the computer, as it is known here. `state`:
 *  idle, connecting (no control yet), opening, waiting (the person there is
 *  asked), open, lost (comes back by itself), closing, refused, ended. */
export class Shell {
  /** `send(action, fields)`; `begin(status)`: an empty screen, the output of
   *  it follows; `draw(bytes, done)`; `changed()`. */
  constructor({ send, begin, draw, changed }, clock = CLOCK) {
    Object.assign(this, { send, begin, draw, changed, clock });
    this.state = 'idle';
    this.why = '';
    this.control = false;
    this.size = { cols: 80, rows: 24 };
    this.turn = 0;
    this.input = new Sender((bytes) => this.send('input', { data: encode(bytes) }), clock);
    this.acks = new Acks((n) => this.send('ack', { n }), clock);
    this.fresh();
  }

  /** Nothing of before counts any more. */
  fresh() {
    this.turn++;
    this.replaying = 0;
    this.arrived = 0;
    this.input.clear();
    this.acks.clear();
  }

  set(state, why = '') {
    this.clock.never(this.timer);
    this.state = state;
    this.why = why;
    if (state !== 'open') this.fresh();
    this.changed();
  }

  in(...states) { return states.includes(this.state); }

  alive() { return this.in('opening', 'waiting', 'open', 'lost', 'closing'); }

  open() {
    if (this.alive()) return;
    if (this.control) this.ask();
    else this.set('connecting');
  }

  ask() {
    if (this.kill) { this.kill = false; this.send('close', {}); }
    this.set('opening');
    this.told = this.size;
    this.send('open', this.size);
    this.timer = this.clock.later(() => this.set('refused', 'silent'), SILENCE);
  }

  /** The picture came: this connection is the one in control. */
  connected() {
    this.control = true;
    if (this.in('connecting', 'lost')) this.ask();
    else if (this.kill) { this.kill = false; this.send('close', {}); }
  }

  /** The connection is gone, or the session on it. */
  lost() {
    this.control = false;
    if (this.in('closing')) { this.kill = true; this.set('ended', 'closed'); }
    else if (this.in('opening', 'waiting', 'open')) this.set('lost');
  }

  /** The person here wants it gone. */
  close() {
    if (this.in('opening', 'waiting', 'open')) {
      this.send('close', {});
      this.set('closing');
      this.timer = this.clock.later(() => this.set('ended', 'closed'), CLOSING);
    } else if (this.in('lost')) {
      this.kill = true;
      this.set('ended', 'closed');
    } else if (this.in('connecting')) this.set('idle');
  }

  /** The person leaves. 'told': something was sent that has to get there;
   *  'owed': it is to be closed, and this connection cannot say so (`Owed`). */
  leave() {
    const told = this.control && this.in('opening', 'waiting', 'open', 'closing');
    const owed = this.in('lost') || !!this.kill;
    if (told && !this.in('closing')) this.send('close', {});
    this.clock.never(this.timer);
    this.state = 'idle';
    this.kill = false;
    this.fresh();
    return owed ? 'owed' : told ? 'told' : '';
  }

  resize(size) {
    this.size = size;
    if (!this.in('open') || (this.told.cols === size.cols && this.told.rows === size.rows)) return;
    this.told = size;
    this.send('resize', size);
  }

  /** Whether what is typed gets there (what xterm says while what was shown
   *  before is drawn are answers to programs long since answered). */
  typing() { return this.in('open') && !this.replaying; }

  /** False: too much waits already, nothing of it is sent. */
  type(bytes, apart = false) { return !this.typing() || this.input.push(bytes, apart); }

  received(payload) {
    const m = read(payload);
    if (!m) return;
    if (m.action === 'waiting') {
      if (this.in('opening')) this.set('waiting');
    } else if (m.action === 'opened') {
      if (!this.in('opening', 'waiting') && this.why !== 'silent') return;
      this.set('open', m.status);
      this.fresh();
      this.begin(m.status);
      this.resize(this.size);
    } else if (m.action === 'refused') {
      if (this.in('opening', 'waiting')) this.set('refused', m.status);
    } else if (m.action === 'ended') {
      // (While opening or waiting it is said of the one before.)
      if (this.in('open', 'closing')) this.set('ended', m.status);
    } else if (m.action === 'output') this.output(m);
  }

  output({ data, n, replay }) {
    if (!this.in('open') || n <= this.arrived) return;
    this.arrived = n;
    const { turn } = this;
    if (replay) this.replaying++;
    this.draw(data, () => {
      if (turn !== this.turn) return;
      if (replay) this.replaying--;
      this.acks.upTo(n);
    });
  }
}

/** A shell that is to be closed, with no connection to say it over. The agent
 *  takes `close` from the connection in control only, and would let it run for
 *  two more minutes: one more connection takes control, says it and gives the
 *  control back. Nobody signs out for it. */
export class Owed {
  /** `connect()`: a connection, {send(type, payload), close}. */
  constructor(connect, clock = CLOCK) {
    this.clock = clock;
    this.done = false;
    this.until = clock.later(() => this.over(), 10000);
    this.run(connect);
  }

  async run(connect) {
    while (!this.done) {
      let line = null;
      try { line = await connect(); } catch { /* not there yet */ }
      if (this.done) { line?.close(); return; }
      if (line) {
        const target_id = 'this';
        line.send('RequestSession', { width: 640, height: 480, fps: 30, bitrate: 3000, codec: 'h264', display_id: null, decode_codecs: ['h264'] });
        line.send('Terminal', { target_id, action: 'close' });
        line.send('EndSession', { target_id });
        // (Closed at once, it may not get there.)
        this.clock.later(() => { this.over(); line.close(); }, 300);
        return;
      }
      await new Promise((go) => this.clock.later(go, 500));
    }
  }

  over() {
    this.clock.never(this.until);
    this.done = true;
  }

  /** Whether it still was owed: who stops it sees to it. */
  stop() {
    const was = !this.done;
    this.over();
    return was;
  }
}
