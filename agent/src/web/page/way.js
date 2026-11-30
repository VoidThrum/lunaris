// The ways to a computer: the page it serves itself (requests and a
// WebSocket, to where this page came from), and PhoLink's page on GitHub
// (WebTransport, to a computer whose certificate the link named).

export const DIRECT = location.origin === 'https://voidthrum.github.io';

import { hex, local, message } from './bind.js';

/** Nobody answers; `null` results mean the computer said no. */
export class Unreachable extends Error {}

export class Served {
  constructor() { this.origin = location.origin; }

  async call(path, body) {
    let r;
    try {
      r = await fetch(path, {
        signal: AbortSignal.timeout(20000),
        ...(body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
      });
    } catch { throw new Unreachable(); }
    return r.ok ? r.json() : null;
  }

  pairingOpen() { return this.call('/api/state').then((s) => !!s?.pairing); }
  pair(code, password, name, key) { return this.call('/api/pair', { code, password, name, public_key: key }); }
  pairLink(secret, name, key) { return this.call('/api/pair-link', { secret, name, public_key: key }); }
  status(request) { return this.call(`/api/pair/${request}`); }
  known(device) { return this.call('/api/known', { device }).then((r) => r?.known !== false); }
  nonce() { return this.call('/api/nonce').then((r) => r?.nonce); }
  async login(login) { return (await this.call('/api/login', login)) ? this.resume() : null; }
  resume() { return this.call('/api/session'); }
  /** As `resume`, with what is true now. */
  again() { return this.resume(); }
  logout() { return this.call('/api/logout', {}); }
  close() {}

  /** The signaling of a signed-in page: {send, close}. */
  connect(message, closed) {
    const ws = new WebSocket(`wss://${location.host}/ws`);
    return new Promise((done, fail) => {
      ws.onopen = () => done({ send: (text) => { if (ws.readyState === WebSocket.OPEN) ws.send(text); }, close: () => { ws.onclose = null; ws.close(); } });
      ws.onmessage = (m) => message(m.data);
      ws.onclose = () => { fail(new Unreachable()); closed(); };
    });
  }
}

const bytes = (hex) => new Uint8Array(hex.match(/../g).map((b) => parseInt(b, 16)));

/** What a computer may say in one line, and how much may wait to be taken,
 *  before the browser is signed in there; and in one line after that. */
const LINE = 256 * 1024;
const LONG_LINE = 2 * 1024 * 1024;
const WAITING = 64;

/** One WebTransport connection: lines of JSON both ways. */
export class Wire {
  /** To whichever address answers first. The browser refuses a computer whose
   *  certificate is none of `hashes`, before anything is sent. */
  static async open({ addresses, port, hashes }, wait) {
    // (All: which of them is in use now is not known here.)
    const now = hashes.map((h) => ({ algorithm: 'sha-256', value: bytes(h) }));
    const tries = addresses.map((a) => {
      const host = a.includes(':') ? `[${a}]` : a;
      const transport = new WebTransport(`https://${host}:${port}/pholink`, { serverCertificateHashes: now });
      transport.closed.catch(() => {});
      return { transport, ready: transport.ready.then(() => transport) };
    });
    for (const { ready } of tries) ready.catch(() => {});
    let timer;
    let first = null;
    try {
      first = await Promise.race([Promise.any(tries.map((x) => x.ready)), new Promise((_, fail) => { timer = setTimeout(() => fail(new Unreachable()), wait); })]);
    } catch { throw new Unreachable(); } finally {
      clearTimeout(timer);
      for (const { transport, ready } of tries) if (transport !== first) ready.then(() => transport.close(), () => {});
    }
    try {
      return new Wire(first, await first.createBidirectionalStream());
    } catch {
      first.close();
      throw new Unreachable();
    }
  }

  constructor(transport, stream) {
    this.transport = transport;
    this.writer = stream.writable.getWriter();
    this.asked = new Map();
    this.next = 0;
    this.lines = [];
    this.read(stream.readable.getReader());
  }

  async read(reader) {
    const text = new TextDecoder();
    let rest = '';
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        const parts = (rest + text.decode(value, { stream: true })).split('\n');
        rest = parts.pop();
        for (const line of parts) this.line(this.fits(line));
        this.fits(rest);
      }
    } catch { /* gone */ }
    this.gone = true;
    reader.cancel().catch(() => {});
    this.lines = [];
    for (const { fail } of this.asked.values()) fail(new Unreachable());
    this.asked.clear();
    this.transport.close();
    this.closed?.();
  }

  /** (Only a connection that is signed in has somebody who takes messages.) */
  fits(line) {
    if (line.length > (this.message ? LONG_LINE : LINE)) throw new Error('too long');
    return line;
  }

  line(line) {
    const m = JSON.parse(line);
    if (!m) return;
    if (m.id !== undefined && this.asked.has(m.id)) {
      this.asked.get(m.id).done(m.error ? null : m);
      this.asked.delete(m.id);
    } else if (m.type) {
      if (this.message) this.message(line);
      else {
        this.lines.push(line);
        if (this.lines.length > WAITING || this.lines.reduce((n, l) => n + l.length, 0) > LINE) throw new Error('too much');
      }
    }
  }

  write(text) { return this.writer.write(new TextEncoder().encode(`${text}\n`)).catch(() => {}); }

  ask(op, fields = {}) {
    if (this.gone) return Promise.reject(new Unreachable());
    const id = ++this.next;
    const answer = new Promise((done, fail) => this.asked.set(id, { done, fail }));
    this.write(JSON.stringify({ op, id, ...fields }));
    return answer;
  }

  close() { this.closed = null; try { this.transport.close(); } catch { /* closed */ } }
}

/** 'granted', 'prompt', 'denied', or null where the browser does not ask. */
export const localNetwork = async () => {
  for (const name of ['local-network', 'local-network-access']) {
    const state = await navigator.permissions?.query({ name }).then((p) => p.state, () => null);
    if (state) return state;
  }
  return null;
};

export class Direct {
  /** `computer`: {addresses, port, hashes}. */
  constructor(computer) {
    this.computer = computer;
    this.origin = location.origin;
  }

  async wire() {
    if (this.over) throw new Unreachable();
    if (!this.open || this.open.gone) {
      // (As long as the person reads the browser's question.)
      const wait = (await localNetwork()) === 'prompt' ? 120000 : 8000;
      const open = await Wire.open(this.computer, wait);
      if (this.over) { open.close(); throw new Unreachable(); }
      this.open = open;
    }
    return this.open;
  }

  async ask(op, fields) { return (await this.wire()).ask(op, fields); }

  /** `version`: what the link says (a computer before 0.9.6: nothing). */
  pairLink(secret, name, key, version) { return this.ask(version === 2 ? 'pair_begin' : 'pair', { secret, name, public_key: key }); }
  reveal(request, nonce) { return this.ask('pair_reveal', { request, nonce }).then((r) => r?.nonce); }
  status(request) { return this.ask('status', { request }); }
  /** `passkey`: what this device may do there with one (an older PhoLink
   *  knows none). */
  known(device) { return this.ask('known', { device }).then((r) => { this.passkey = r?.passkey ?? ''; return r?.known !== false; }); }
  nonce() { return this.ask('nonce').then((r) => r?.nonce); }

  async login(login) { return this.entered(await this.ask('login', login)); }

  async resume() {
    if (!this.token) return null;
    // Signed in already: that connection is for signaling, not for asking.
    if (this.ready && !this.open?.gone) return this.about;
    return this.entered(await this.ask('resume', { token: this.token, ...await this.proof() }));
  }

  /** That this still is the browser the session was given to: a token taken
   *  out of a page is worth nothing elsewhere. (An older PhoLink takes none.) */
  async proof() {
    if (!this.about?.bound) return {};
    const of = hex(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(this.token)));
    return this.signed('resume', [of]);
  }

  async signed(what, more) {
    const { id: device, cert, key, bind } = this.computer;
    const { nonce } = await this.ask('nonce') ?? {};
    if (!nonce) return {};
    const text = message(what, { origin: this.origin, cert, device, nonce, bind, more });
    return { nonce, signature: hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, key, new TextEncoder().encode(text))) };
  }

  entered(about) {
    this.ready = !!about;
    if (about) {
      this.token = about.token ?? this.token;
      this.about = about;
    }
    return about;
  }

  again() {
    this.drop();
    return this.resume();
  }

  drop() {
    this.open?.close();
    this.open = null;
    this.ready = false;
  }

  /** Not used any more: nothing is sent from here on. */
  close() {
    this.over = true;
    this.drop();
  }

  async logout() {
    this.drop();
    const token = this.token;
    this.token = null;
    if (!token) return;
    // (With the key: so that it is forgotten there also when the session has
    // ended already.)
    const proof = this.about?.signout === true ? { device: this.computer.id, ...await this.signed('logout').catch(() => ({})) } : {};
    await this.ask('logout', { token, ...(proof.signature && proof) }).catch(() => {});
  }

  /** (One after the other: each takes the wire it opened.) */
  connect(message, closed) {
    const next = (this.connecting ?? Promise.resolve()).catch(() => {}).then(() => this.connectNow(message, closed));
    this.connecting = next;
    return next;
  }

  async connectNow(message, closed) {
    if (!await this.resume()) throw new Unreachable();
    const wire = this.open;
    this.ready = false;
    this.open = null;
    const end = () => { closed(); };
    if (wire.gone) throw new Unreachable();
    wire.closed = end;
    wire.message = message;
    for (const line of wire.lines.splice(0)) message(line);
    return { send: (text) => wire.write(text), close: () => wire.close() };
  }
}

/** Where a computer is and which certificates it has, as a link or the
 *  computer itself says it; null for anything else. */
export const readPlace = ({ n, p, a, h }) => {
  const good = typeof n === 'string' && Number.isInteger(p) && p > 0 && p < 65536
    && Array.isArray(a) && a.length > 0 && a.length <= 16 && a.every((x) => typeof x === 'string' && /^[0-9a-fA-F.:]{2,45}$/.test(x) && local(x))
    && Array.isArray(h) && h.length > 0 && h.length <= 128 && h.every((x) => typeof x === 'string' && /^[0-9a-f]{64}$/.test(x));
  return good ? { name: n.slice(0, 64), port: p, addresses: a, hashes: h } : null;
};

/** What a link says after its `#`, or null. */
export const readLink = (hash) => {
  try {
    const text = atob(hash.replace(/^#/, '').replace(/-/g, '+').replace(/_/g, '/'));
    const link = JSON.parse(new TextDecoder().decode(Uint8Array.from(text, (c) => c.charCodeAt(0))));
    const place = readPlace(link);
    // Without a secret it only says where a computer is now.
    if (place && link.s === undefined) return { ...place, secret: null };
    return place && /^[0-9a-f]{32}$/.test(link.s) ? { ...place, secret: link.s, version: link.v === 2 ? 2 : 1 } : null;
  } catch { return null; }
};
