// Pairing and sign-in. The device's key is made here and cannot be taken
// out of this browser (not extractable, kept in IndexedDB).
import { t, language } from './text.js';
import { DIRECT, Direct, Served, Unreachable, localNetwork, readLink, readPlace } from './way.js';
import { Viewer } from './viewer.js';

const $ = (id) => document.getElementById(id);
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('');
const say = (text) => { $('message').textContent = text; };
const show = (id) => {
  for (const s of ['home', 'wait', 'none', 'pair', 'check', 'login', 'in']) $(s).hidden = s !== id;
  $('back').hidden = !DIRECT || id === 'home';
};
const busy = (text) => { $('waiting').textContent = text; $('ask').hidden = true; say(''); show('wait'); };

// (The page on GitHub has no header to keep it out of other pages.) Nothing
// below runs there: no link is taken, no button does anything.
if (window.top !== window) {
  say(t('Đang mở trong trang khác: không dùng được.'));
  throw new Error('framed');
}

let viewer = null;
let way = DIRECT ? null : new Served();
/** Who this browser is to the computer at hand: {id, cert, key}; on PhoLink's
 *  page also {name, addresses, port, hashes}. */
let me = null;
/** Raised by everything the person starts: what still runs of before, stops. */
let turn = 0;

const db = () => new Promise((done, fail) => {
  const open = indexedDB.open('pholink', 1);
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
// A name of our own: what a computer says of itself must not name another's.
const place = (m) => (DIRECT ? m.place : 'me');
const load = () => store('readonly', (s) => s.get('me'));
const all = () => store('readonly', (s) => s.getAll());
const keep = (m) => store('readwrite', (s) => s.put(m, place(m)));
const forget = (m) => store('readwrite', (s) => s.delete(place(m)));

const browserName = () => {
  const ua = navigator.userAgent;
  const name = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : 'Browser';
  const os = /Android/.test(ua) ? 'Android' : /iPhone|iPad/.test(ua) ? 'iOS' : /Windows/.test(ua) ? 'Windows' : /Mac OS/.test(ua) ? 'macOS' : /Linux/.test(ua) ? 'Linux' : '';
  return os ? `${name} (${os})` : name;
};

/** What this page was opened with, out of the address bar (and so of the
 *  history) at once. */
const takeLink = () => {
  const hash = location.hash;
  if (!hash) return null;
  history.replaceState(null, '', location.pathname);
  if (DIRECT) return readLink(hash) ?? 'broken';
  return /^#lm=([0-9a-f]{32})$/.exec(hash)?.[1] ?? null;
};

const newKey = async () => {
  const key = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign', 'verify']);
  return { key: key.privateKey, publicKey: hex(await crypto.subtle.exportKey('raw', key.publicKey)) };
};

/** Shows the number and waits for the person at the computer. Worked out
 *  here, from the key made here. */
const accepted = async (request, publicKey, code, mine) => {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`pholink pair v1\n${publicKey}\n${code}`));
  $('number').textContent = String(new DataView(digest).getUint32(0) % 1000000).padStart(6, '0');
  show('check');
  for (const until = Date.now() + 600000; mine === turn && Date.now() < until;) {
    await new Promise((r) => setTimeout(r, 1000));
    const status = await way.status(request).catch(() => null);
    if (!status || status.state === 'waiting') continue;
    return status.state === 'accepted' ? status : null;
  }
  return null;
};

/** Signs in with the password, or once with the ticket of a link. */
const signIn = async (proof) => {
  const nonce = await way.nonce();
  if (!nonce) return null;
  const text = `pholink login v1\n${way.origin}\n${me.cert}\n${me.id}\n${nonce}`;
  const signature = hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, me.key, new TextEncoder().encode(text)));
  return way.login({ device: me.id, nonce, signature, ...proof });
};

const askPassword = (text = '') => {
  say(text);
  $('passwordOf').textContent = me.name ? t('Mật khẩu của {0}', me.name) : t('Mật khẩu');
  $('username').value = me.name ?? location.host;
  $('reveal').checked = false;
  $('password').type = 'password';
  show('login');
  $('password').focus();
};

const REMOVED = () => t('Máy kia đã xóa thiết bị này. Ở máy đó, mở PhoLink, bấm “Cho máy khác điều khiển” để thêm lại.');
const removed = async () => {
  await forget(me);
  me = null;
  await begin(REMOVED());
};

/** Why the computer at hand cannot be reached, for a person. */
const unreachable = async () => {
  if (!DIRECT) return t('Không kết nối được.');
  if ((await localNetwork()) === 'denied') return t('Trình duyệt đang chặn trang này truy cập mạng nội bộ. Bấm biểu tượng bên trái địa chỉ trang, bật quyền mạng nội bộ, rồi thử lại.');
  return t('Không tìm thấy {0}. Kiểm tra máy đó đang bật, PhoLink đang chạy, và hai máy chung mạng Wi-Fi hoặc VPN.', me?.name ?? '');
};

/** Runs what the person asked for; says what went wrong. */
const run = async (work) => {
  const mine = ++turn;
  try { await work(mine); } catch (e) {
    if (mine !== turn) return;
    if (!(e instanceof Unreachable)) console.error(e);
    await begin(await unreachable());
  }
};

const reach = async (computer) => {
  me = computer;
  way = new Direct(computer);
  busy(t('Đang kết nối tới {0}…', computer.name));
  if ((await localNetwork()) === 'prompt') $('ask').hidden = false;
  await way.wire();
};

const byLink = async (link, mine) => {
  say('');
  let secret = link;
  if (DIRECT) {
    if (link === 'broken') { await begin(t('Link này hỏng. Xin link mới từ máy kia.')); return; }
    await reach(link);
    secret = link.secret;
  }
  const { key, publicKey } = await newKey();
  const asked = await way.pairLink(secret, browserName(), publicKey);
  const status = asked && await accepted(asked.request, publicKey, secret, mine);
  if (mine !== turn) return;
  if (!status) { await begin(asked ? t('Máy kia đã từ chối, hoặc hết giờ.') : t('Link đã dùng, hết hạn hoặc sai. Xin link mới từ máy kia.')); return; }
  me = { id: status.device, cert: status.cert, key };
  if (DIRECT) {
    Object.assign(me, { place: crypto.randomUUID(), name: link.name, addresses: link.addresses, port: link.port, hashes: link.hashes });
    // Paired again: in the place of the old one. The same computer is who has
    // a certificate of it, which the browser just checked; not who says so.
    for (const old of await all()) if (link.hashes.every((h) => old.hashes.includes(h))) await forget(old);
  }
  await keep(me);
  const about = status.ticket ? await signIn({ ticket: asked.request }) : null;
  if (about) await entered(about);
  else askPassword();
};

/** Where one starts: the computers here, or this computer's sign-in. */
const begin = async (text = '') => {
  if (DIRECT) {
    way = null;
    const list = await all();
    $('computers').replaceChildren(...list.map((m) => {
      const row = document.createElement('li');
      const open = document.createElement('button');
      open.type = 'button';
      open.textContent = m.name;
      open.addEventListener('click', () => run(() => choose(m)));
      const drop = document.createElement('button');
      drop.type = 'button';
      drop.className = 'quiet';
      drop.textContent = '✕';
      drop.title = t('Xóa khỏi danh sách');
      drop.setAttribute('aria-label', `${t('Xóa khỏi danh sách')}: ${m.name}`);
      drop.addEventListener('click', () => run(async () => { await forget(m); await begin(); }));
      row.append(open, drop);
      return row;
    }));
    $('empty').hidden = list.length > 0;
    say(text);
    show('home');
    return;
  }
  me = await load();
  if (me) { askPassword(text); return; }
  say(text);
  await waitForPairing(turn);
};

const choose = async (computer) => {
  await reach(computer);
  if (!await way.known(me.id)) { await removed(); return; }
  askPassword();
};

const waitForPairing = async (mine) => {
  const open = await way.pairingOpen().catch(() => false);
  if (mine !== turn) return;
  if (open) { show('pair'); $('code').focus(); return; }
  show('none');
  setTimeout(() => waitForPairing(mine), 3000);
};

$('pair').addEventListener('submit', (e) => {
  e.preventDefault();
  run(async (mine) => {
    say('');
    const { key, publicKey } = await newKey();
    const asked = await way.pair($('code').value, $('pairPassword').value, browserName(), publicKey);
    const code = $('code').value.replace(/[\s-]/g, '').toUpperCase();
    $('pairPassword').value = '';
    $('code').value = '';
    const status = asked && await accepted(asked.request, publicKey, code, mine);
    if (mine !== turn) return;
    if (!status) { await begin(asked ? t('Máy kia đã từ chối, hoặc hết giờ.') : t('Sai mật khẩu, hoặc thử quá nhiều lần. Đợi một phút nếu chắc là đúng.')); return; }
    me = { id: status.device, cert: status.cert, key };
    await keep(me);
    askPassword();
  });
});

$('reveal').addEventListener('change', () => { $('password').type = $('reveal').checked ? 'text' : 'password'; });

$('login').addEventListener('submit', (e) => {
  e.preventDefault();
  run(async () => {
    say('');
    const password = $('password').value;
    const about = await signIn({ password });
    if (!about) {
      // Removed there, or that computer was set up anew.
      if (!await way.known(me.id)) { await removed(); return; }
      askPassword(t('Sai mật khẩu, hoặc thử quá nhiều lần. Đợi một phút nếu chắc là đúng.'));
      $('password').select();
      return;
    }
    $('password').value = '';
    await entered(about);
  });
});

const control = (about) => {
  say('');
  document.querySelector('main').hidden = true;
  $('session').hidden = false;
  $('name').textContent = about.computer;
  viewer = new Viewer(way, about, (reason) => run(async () => {
    viewer = null;
    $('session').hidden = true;
    document.querySelector('main').hidden = false;
    $('computer').textContent = about.computer;
    say(reason);
    show('in');
    const still = await way.resume().catch(() => undefined);
    if (still === null) {
      if (await way.known(me.id).catch(() => true)) askPassword(reason);
      else await removed();
    }
  }));
  window.lunaris = { stats: () => viewer?.stats() };
};

const entered = async (about) => {
  if (DIRECT) {
    // Where it is now, and the certificates to come.
    const now = readPlace({ n: me.name, p: about.port, a: about.addresses, h: about.hashes });
    if (now) me = { ...me, ...now };
    await keep(me);
    way.computer = me;
  }
  control(about);
};

$('go').addEventListener('click', () => run(async () => {
  const about = await way.resume();
  if (about) await entered(about);
  else askPassword();
}));
$('out').addEventListener('click', () => run(async () => {
  await way.logout().catch(() => {});
  if (DIRECT) await begin();
  else location.reload();
}));
$('back').addEventListener('click', () => run(() => begin()));

const start = async (mine) => {
  if (!window.isSecureContext || !crypto.subtle) { say(t('Trình duyệt này không đủ an toàn để dùng.')); return; }
  if (DIRECT && !('WebTransport' in window)) { say(t('Trình duyệt này chưa mở link được. Dùng Chrome hoặc Edge bản mới.')); return; }
  const link = takeLink();
  if (link) { await byLink(link, mine); return; }
  if (!DIRECT) {
    const about = await way.resume();
    if (about) { me = await load(); await entered(about); return; }
  }
  await begin();
};

document.documentElement.lang = language();
for (const e of document.querySelectorAll('[data-t]')) e.textContent = t(e.textContent);
for (const e of document.querySelectorAll('[data-label]')) { e.title = t(e.dataset.label); e.setAttribute('aria-label', e.title); }
window.addEventListener('hashchange', () => { const link = takeLink(); if (link && !viewer) run((mine) => byLink(link, mine)); });
run(start);
