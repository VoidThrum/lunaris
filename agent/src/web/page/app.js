// Pairing and sign-in. The device's key is made here and cannot be taken
// out of this browser (not extractable, kept in IndexedDB).
import { Viewer } from '/viewer.js';

const $ = (id) => document.getElementById(id);
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('');
const show = (id) => { for (const s of ['none', 'pair', 'check', 'login', 'in']) $(s).hidden = s !== id; };
const say = (text) => { $('message').textContent = text; };
const DENIED = 'Không vào được. Kiểm tra lại rồi thử lại.';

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

const start = async () => {
  if (!window.isSecureContext || !crypto.subtle) { say('Trình duyệt này không đủ an toàn để dùng.'); return; }
  if (await call('/api/session')) { await entered(); return; }
  if (await load()) { show('login'); $('password').focus(); return; }
  await waitForPairing();
};

const waitForPairing = async () => {
  const state = await call('/api/state').catch(() => null);
  if (state?.pairing) { show('pair'); $('code').focus(); return; }
  show('none');
  setTimeout(waitForPairing, 3000);
};

$('pair').addEventListener('submit', async (e) => {
  e.preventDefault();
  say('');
  const key = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign', 'verify']);
  const publicKey = hex(await crypto.subtle.exportKey('raw', key.publicKey));
  const asked = await call('/api/pair', { code: $('code').value, password: $('pairPassword').value, name: browserName(), public_key: publicKey });
  const code = $('code').value.replace(/[\s-]/g, '').toUpperCase();
  $('pairPassword').value = '';
  $('code').value = '';
  if (!asked) { say(DENIED); await waitForPairing(); return; }
  // Worked out here, from the key made here.
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`lunaris-mini pair v1\n${publicKey}\n${code}`));
  $('number').textContent = String(new DataView(digest).getUint32(0) % 1000000).padStart(6, '0');
  show('check');
  for (;;) {
    await new Promise((r) => setTimeout(r, 1000));
    const status = await call(`/api/pair/${asked.request}`).catch(() => null);
    if (status?.state === 'waiting' || status === null) continue;
    if (status.state !== 'accepted') { say('Máy kia đã từ chối, hoặc hết giờ.'); await waitForPairing(); return; }
    await keep({ id: status.device, cert: status.cert, key: key.privateKey });
    show('login');
    $('password').focus();
    return;
  }
});

$('login').addEventListener('submit', async (e) => {
  e.preventDefault();
  say('');
  const me = await load();
  const got = await call('/api/nonce');
  if (!me || !got) { say(DENIED); return; }
  const text = `lunaris-mini login v1\n${location.origin}\n${me.cert}\n${me.id}\n${got.nonce}`;
  const signature = hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, me.key, new TextEncoder().encode(text)));
  const ok = await call('/api/login', { device: me.id, nonce: got.nonce, signature, password: $('password').value });
  $('password').value = '';
  if (!ok) {
    say(DENIED);
    // Revoked here, or the computer was set up anew: it can be paired again.
    if ((await call('/api/state'))?.pairing) { await forget(); await waitForPairing(); }
    return;
  }
  await entered();
});

let viewer = null;
let clipboard = false;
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
