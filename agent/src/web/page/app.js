// Pairing and sign-in. The device's key is made here and cannot be taken
// out of this browser (not extractable, kept in IndexedDB).
import { Viewer } from '/viewer.js';

const $ = (id) => document.getElementById(id);
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('');
const show = (id) => { for (const s of ['none', 'pair', 'check', 'login', 'in']) $(s).hidden = s !== id; };
const say = (text) => { $('message').textContent = text; };
const DENIED = 'Không vào được. Kiểm tra lại rồi thử lại.';

let viewer = null;
let clipboard = false;

const db = () => new Promise((done, fail) => {
  const open = indexedDB.open('lunaris-mini', 1);
  open.onupgradeneeded = () => open.result.createObjectStore('device');
  open.onsuccess = () => done(open.result);
  open.onerror = () => fail(open.error);
});
const store = async (mode, work) => {
  const base = await db();
  return new Promise((done, fail) => {
    const t = base.transaction('device', mode);
    const r = work(t.objectStore('device'));
    t.oncomplete = () => { base.close(); done(r.result); };
    t.onerror = () => { base.close(); fail(t.error); };
  });
};
const load = () => store('readonly', (s) => s.get('me'));
const keep = (me) => store('readwrite', (s) => s.put(me, 'me'));
const forget = () => store('readwrite', (s) => s.delete('me'));

const call = async (path, body) => {
  const r = await fetch(path, body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  return r.ok ? r.json() : null;
};

const browserName = () => {
  const ua = navigator.userAgent;
  const name = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : 'Browser';
  const os = /Android/.test(ua) ? 'Android' : /iPhone|iPad/.test(ua) ? 'iOS' : /Windows/.test(ua) ? 'Windows' : /Mac OS/.test(ua) ? 'macOS' : /Linux/.test(ua) ? 'Linux' : '';
  return os ? `${name} (${os})` : name;
};

/** The secret of a link this page was opened with, out of the address bar
 *  (and so of the history) at once. */
const takeLink = () => {
  const found = /^#lm=([0-9a-f]{32})$/.exec(location.hash);
  if (location.hash) history.replaceState(null, '', '/');
  return found?.[1] ?? null;
};
const link = takeLink();
window.addEventListener('hashchange', () => { const l = takeLink(); if (l) { if (viewer) return; byLink(l).catch(() => say('Không kết nối được.')); } });

const newKey = async () => {
  const key = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign', 'verify']);
  return { key: key.privateKey, publicKey: hex(await crypto.subtle.exportKey('raw', key.publicKey)) };
};

/** Shows the number and waits for the person at the computer. Worked out
 *  here, from the key made here. */
const accepted = async (request, publicKey, code, prove) => {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`lunaris-mini pair v1\n${publicKey}\n${code}`));
  $('number').textContent = String(new DataView(digest).getUint32(0) % 1000000).padStart(6, '0');
  $('prove').hidden = !prove;
  show('check');
  for (;;) {
    await new Promise((r) => setTimeout(r, 1000));
    const status = await call(`/api/pair/${request}`).catch(() => null);
    if (status?.state === 'waiting' || status === null) continue;
    return status.state === 'accepted' ? status : null;
  }
};

/** Signs in with the password, or once with the ticket of a link. */
const signIn = async (me, proof) => {
  const got = await call('/api/nonce');
  if (!got) return false;
  const text = `lunaris-mini login v1\n${location.origin}\n${me.cert}\n${me.id}\n${got.nonce}`;
  const signature = hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, me.key, new TextEncoder().encode(text)));
  return !!await call('/api/login', { device: me.id, nonce: got.nonce, signature, ...proof });
};

let linking = false;
const byLink = async (secret) => {
  if (linking) return;
  linking = true;
  say('');
  const { key, publicKey } = await newKey();
  const asked = await call('/api/pair-link', { secret, name: browserName(), public_key: publicKey });
  const status = asked && await accepted(asked.request, publicKey, secret, !asked.vpn);
  linking = false;
  if (!status) { say(asked ? 'Máy kia đã từ chối, hoặc hết giờ.' : 'Link đã dùng, hết hạn hoặc sai. Xin link mới từ máy kia.'); await ready(); return; }
  const me = { id: status.device, cert: status.cert, key };
  await keep(me);
  if (await signIn(me, { ticket: asked.request })) await entered();
  else { show('login'); $('password').focus(); }
};

const start = async () => {
  if (!window.isSecureContext || !crypto.subtle) { say('Trình duyệt này không đủ an toàn để dùng.'); return; }
  if (await call('/api/session')) { await entered(); return; }
  if (link) { await byLink(link); return; }
  await ready();
};

const ready = async () => {
  if (await load()) { show('login'); $('password').focus(); return; }
  await waitForPairing();
};

const waitForPairing = async () => {
  if (linking) return;
  const state = await call('/api/state').catch(() => null);
  if (linking) return;
  if (state?.pairing) { show('pair'); $('code').focus(); return; }
  show('none');
  setTimeout(waitForPairing, 3000);
};

$('pair').addEventListener('submit', async (e) => {
  e.preventDefault();
  say('');
  const { key, publicKey } = await newKey();
  const asked = await call('/api/pair', { code: $('code').value, password: $('pairPassword').value, name: browserName(), public_key: publicKey });
  const code = $('code').value.replace(/[\s-]/g, '').toUpperCase();
  $('pairPassword').value = '';
  $('code').value = '';
  if (!asked) { say(DENIED); await waitForPairing(); return; }
  const status = await accepted(asked.request, publicKey, code, false);
  if (!status) { say('Máy kia đã từ chối, hoặc hết giờ.'); await waitForPairing(); return; }
  await keep({ id: status.device, cert: status.cert, key });
  show('login');
  $('password').focus();
});

$('login').addEventListener('submit', async (e) => {
  e.preventDefault();
  say('');
  const me = await load();
  const ok = me && await signIn(me, { password: $('password').value });
  $('password').value = '';
  if (!ok) {
    say(DENIED);
    // Revoked here, or the computer was set up anew: it can be paired again.
    if ((await call('/api/state'))?.pairing) { await forget(); await waitForPairing(); }
    return;
  }
  await entered();
});

const control = () => {
  say('');
  document.querySelector('main').hidden = true;
  $('session').hidden = false;
  viewer = new Viewer(async (reason) => {
    viewer = null;
    $('session').hidden = true;
    document.querySelector('main').hidden = false;
    say(reason);
    if (!await call('/api/session').catch(() => null)) show('login');
  }, clipboard);
  window.lunaris = { stats: () => viewer?.stats() };
};
$('go').addEventListener('click', control);
$('out').addEventListener('click', async () => { await call('/api/logout', {}); location.reload(); });

const entered = async () => {
  const session = await call('/api/session');
  if (!session) { show('login'); return; }
  $('computer').textContent = session.computer;
  clipboard = session.clipboard === true;
  show('in');
  control();
};

start().catch(() => say('Không kết nối được.'));
