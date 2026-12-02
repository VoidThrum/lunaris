// Pairing and sign-in. The device's key is made here and cannot be taken
// out of this browser (not extractable, kept in IndexedDB).
import { t, language, speak } from './text.js';
import { DIRECT, Direct, Served, Unreachable, localNetwork, readLink, readPlace } from './way.js';
import { Viewer, forgetOwed } from './viewer.js';
import * as passkey from './passkey.js';
import * as others from './others.js';
import { agreed, hex, message, oldNumber, owners } from './bind.js';

const $ = (id) => document.getElementById(id);
const say = (text) => { $('message').textContent = text; };
const show = (id) => {
  for (const s of ['home', 'wait', 'none', 'pair', 'check', 'login', 'in']) $(s).hidden = s !== id;
  $('back').hidden = !DIRECT || id === 'home';
  // (What they say is of the page on GitHub. At home in full.)
  for (const s of ['pitch', 'guide', 'links']) $(s).hidden = !DIRECT || id !== 'home';
  $('about').hidden = !DIRECT || id === 'home';
  $('wakeBy').hidden = true;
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
/** Raised by everything the person starts: what still runs of before, stops.
 *  After each wait what goes on looks (`still`); and what is sent goes to the
 *  computer it was meant for, never to whichever is at hand by then: `way` and
 *  `me` are read once, before the first wait. */
let turn = 0;
/** The computer that is to be woken, once the one at hand let this browser in. */
let waking = null;
class Stopped extends Error {}
/** Ends the browser's question for a finger, when the person goes elsewhere. */
let touch = new AbortController();
const still = (mine) => { if (mine !== turn) throw new Stopped(); };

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
const accepted = async (w, request, number, mine, old = false) => {
  $('number').textContent = number;
  $('oldPairing').hidden = !old;
  const asking = (on) => { $('checkWait').hidden = on; $('agree').hidden = !on; $('agreeNote').hidden = !on; };
  asking(false);
  still(mine);
  show('check');
  for (const until = Date.now() + 600000; mine === turn && Date.now() < until;) {
    await new Promise((r) => setTimeout(r, 1000));
    still(mine);
    const status = await w.status(request).catch(() => null);
    if (!status || status.state === 'waiting') continue;
    if (status.state !== 'accepted') return null;
    // (That it was allowed is the word of whoever answers, who may be in
    // between: only the person knows. Nothing is kept or typed before.)
    if (DIRECT) {
      asking(true);
      await new Promise((go, back) => {
        $('agree').addEventListener('click', go, { once: true, signal: touch.signal });
        touch.signal.addEventListener('abort', () => back(new Stopped()), { once: true });
      });
      still(mine);
    }
    return status;
  }
  return null;
};

/** Signs in with the password, or once with the ticket of a link. */
const signIn = async (w, who, proof, mine, made) => {
  const nonce = made ?? await w.nonce();
  still(mine);
  if (!nonce) return null;
  const text = message('login', { origin: w.origin, cert: who.cert, device: who.id, nonce, bind: who.bind });
  const signature = hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, who.key, new TextEncoder().encode(text)));
  still(mine);
  return w.login({ device: who.id, nonce, signature, ...proof });
};

const askPassword = (text = '') => {
  say(text);
  $('passwordOf').textContent = me.name ? t('Mật khẩu của {0}', me.name) : t('Mật khẩu');
  $('username').value = me.name ?? location.host;
  $('reveal').checked = false;
  $('password').type = 'password';
  if ($('login').hidden) $('password').value = '';
  const there = DIRECT && passkey.offered() ? way?.passkey : '';
  $('byPasskey').hidden = there !== 'ready' || !passkey.kept();
  $('renew').hidden = true;
  $('rememberLine').hidden = !(there === 'allowed' || there === 'expired' || (there === 'ready' && !passkey.kept()));
  $('remember').checked = there === 'expired';
  $('passkeyOff').hidden = there !== 'off';
  show('login');
  $('password').focus();
};

/** In with the passkey: the device's key and an answer of the person's finger. */
const byPasskey = async (w, who, mine) => {
  const nonce = await w.nonce();
  still(mine);
  const said = nonce && await passkey.answer({ origin: w.origin, cert: who.cert, device: who.id, nonce, bind: who.bind }, touch.signal);
  still(mine);
  if (!said) { askPassword(t('Chưa nhận được vân tay. Thử lại, hoặc nhập mật khẩu.')); return; }
  const about = await signIn(w, who, { passkey: said }, mine, nonce);
  still(mine);
  if (about) await entered(w, who, about, mine);
  else { await w.known(who.id); still(mine); askPassword(t('Máy kia không nhận vân tay nữa. Nhập mật khẩu.')); }
};

const WRONG = () => t('Sai mật khẩu, hoặc đã thử quá nhiều lần. Nếu chắc là đúng thì đợi ít phút, hoặc đổi mật khẩu ở máy kia.');
const REMOVED = () => t('Máy kia đã xóa thiết bị này. Ở máy đó, mở PhoLink, bấm “Cho máy khác điều khiển” để thêm lại.');
const removed = async (who, mine) => {
  await forget(who);
  still(mine);
  me = null;
  await begin(REMOVED());
};

const NO_LINKS = () => t('Trình duyệt này chưa mở link được. Dùng Chrome hoặc Edge bản mới, hoặc ở máy kia bấm “Cách khác”.');

/** Why the computer at hand cannot be reached, for a person. */
const unreachable = async () => {
  if (!DIRECT) return t('Không kết nối được.');
  if ((await localNetwork()) === 'denied') return t('Trình duyệt đang chặn trang này truy cập mạng nội bộ. Bấm biểu tượng bên trái địa chỉ trang, bật quyền mạng nội bộ, rồi thử lại.');
  // (It has WebTransport, and refuses these connections.)
  if (/Firefox\//.test(navigator.userAgent)) return NO_LINKS();
  return t('Không tìm thấy {0}. Kiểm tra máy đó đang bật, PhoLink đang chạy, và hai máy chung mạng Wi-Fi hoặc VPN. Nếu máy đó đã đổi địa chỉ, bấm “Copy link địa chỉ mới” ở đó.', me?.name ?? '');
};

/** Runs what the person asked for; says what went wrong. */
const run = async (work) => {
  const mine = ++turn;
  touch.abort();
  touch = new AbortController();
  try { await work(mine); } catch (e) {
    if (mine !== turn) return;
    if (!(e instanceof Unreachable)) console.error(e);
    const gone = e instanceof Unreachable && !waking ? me : null;
    const why = await unreachable();
    await begin(why, gone);
  }
};

const reach = async (computer, mine) => {
  waking = null;
  way?.close();
  const w = new Direct(computer);
  me = computer;
  way = w;
  busy(t('Đang kết nối tới {0}…', computer.name));
  if ((await localNetwork()) === 'prompt') $('ask').hidden = false;
  still(mine);
  await w.wire();
  still(mine);
  return w;
};

const byLink = async (link, mine) => {
  say('');
  let secret = link;
  let w = way;
  if (DIRECT) {
    if (link === 'broken') { await begin(t('Link này hỏng. Xin link mới từ máy kia.')); return; }
    if (!link.secret) { await newAddress(link, mine); return; }
    w = await reach(link, mine);
    secret = link.secret;
  }
  const { key, publicKey } = await newKey();
  still(mine);
  const asked = await w.pairLink(secret, browserName(), publicKey, link.version);
  still(mine);
  // The certificates are the link's, which the browser held the computer to.
  const both = asked && link.version === 2
    ? await agreed({ publicKey, secret, certs: link.hashes }, asked, (theirs) => w.reveal(asked.request, theirs))
    : asked && { number: await oldNumber(publicKey, secret), bind: '' };
  still(mine);
  const status = both && await accepted(w, asked.request, both.number, mine, DIRECT && link.version !== 2);
  still(mine);
  if (!status) { await begin(asked ? t('Máy kia đã từ chối, hoặc hết giờ.') : t('Link đã dùng, hết hạn hoặc sai. Xin link mới từ máy kia.')); return; }
  // (The certificate the digits were of, not one that is said afterwards.)
  const who = { id: status.device, cert: link.version === 2 ? asked.cert : status.cert, key, bind: both.bind };
  if (DIRECT) {
    const others = (await all()).filter((m) => !same(m, link));
    still(mine);
    // (Two of one name are told apart: what a computer is called is its word.)
    const name = others.some((m) => m.name === link.name) ? `${link.name} (${link.addresses[0]})` : link.name;
    Object.assign(who, { place: crypto.randomUUID(), name, addresses: link.addresses, port: link.port, hashes: link.hashes });
    // Paired again: in the place of the old one. The same computer is who has
    // a certificate of it, which the browser just checked; not who says so.
    for (const old of await all()) if (same(old, link)) await forget(old);
  }
  await keep(who);
  still(mine);
  me = who;
  const about = status.ticket ? await signIn(w, who, { ticket: asked.request }, mine) : null;
  still(mine);
  if (about) await entered(w, who, about, mine);
  else askPassword();
};

/** Whether `who` is the computer a link names: by its certificates, all of
 *  them, not by what it calls itself. */
const same = (who, link) => owners([who], link.hashes).length > 0;

/** A link that only says where a paired computer is now. Kept once the
 *  computer was reached there (the browser checked its certificate): such a
 *  link can come from anybody. */
const newAddress = async (link, mine) => {
  const found = owners(await all(), link.hashes);
  still(mine);
  const unknown = () => begin(t('Trình duyệt này chưa được ghép với {0}. Ở máy đó, bấm “Cho máy khác điều khiển”.', link.name));
  if (!found.length) { await unknown(); return; }
  // Whoever answers has one of the link's certificates (the browser checks
  // it). Several here may say they have it: the one it knows is the one, and
  // what it does not know is nobody's reason to delete anything.
  const at = (m) => ({ ...m, addresses: link.addresses, port: link.port });
  const w = await reach({ ...at(found[0]), hashes: link.hashes }, mine);
  for (const m of found) {
    const known = await w.known(m.id);
    still(mine);
    if (!known) continue;
    w.computer = at(m);
    me = w.computer;
    await keep(me);
    still(mine);
    askPassword();
    return;
  }
  await unknown();
};

/** Where one starts: the computers here, or this computer's sign-in. */
const begin = async (text = '', gone = null) => {
  const mine = turn;
  waking = null;
  if (DIRECT) {
    way?.close();
    way = null;
    const list = await all();
    still(mine);
    $('computers').replaceChildren(...list.map((m) => {
      const row = document.createElement('li');
      const open = document.createElement('button');
      open.type = 'button';
      open.textContent = m.name;
      open.addEventListener('click', () => run((now) => choose(m, now)));
      const drop = document.createElement('button');
      drop.type = 'button';
      drop.className = 'quiet';
      drop.textContent = '✕';
      drop.title = t('Xóa khỏi danh sách');
      drop.setAttribute('aria-label', `${t('Xóa khỏi danh sách')}: ${m.name}`);
      drop.addEventListener('click', () => run(async (now) => { forgetOwed(m.id); await forget(m); still(now); await begin(); }));
      row.append(open, drop);
      return row;
    }));
    $('empty').hidden = list.length > 0;
    say(text);
    const can = others.helpers(list, gone);
    $('wakeText').textContent = can.length ? t('Hoặc bật {0} qua một máy đang chạy:', gone.name) : '';
    $('wakers').replaceChildren(...can.map((m) => {
      const ask = document.createElement('button');
      ask.type = 'button';
      ask.className = 'quiet';
      ask.textContent = t('Bật qua {0}', m.name);
      ask.addEventListener('click', () => run((now) => wakeBy(m, gone, now)));
      return ask;
    }));
    show('home');
    $('wakeBy').hidden = !can.length;
    return;
  }
  const who = await load();
  still(mine);
  me = who;
  if (me) { askPassword(text); return; }
  say(text);
  await waitForPairing(mine);
};

/** Signs in to `helper`, only to have it wake `computer`. */
const wakeBy = (helper, computer, mine) => choose(helper, mine, computer);

const choose = async (computer, mine, wake = null) => {
  const w = await reach(computer, mine);
  waking = wake;
  const known = await w.known(computer.id);
  still(mine);
  if (!known) { await removed(computer, mine); return; }
  askPassword(waking ? t('Vào {0} để bật {1}.', computer.name, waking.name) : '');
  // (One touch is all: it is asked for at once.)
  if (!$('byPasskey').hidden) await byPasskey(w, computer, mine);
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
    const w = way;
    const { key, publicKey } = await newKey();
    still(mine);
    const asked = await w.pair($('code').value, $('pairPassword').value, browserName(), publicKey);
    const code = $('code').value.replace(/[\s-]/g, '').toUpperCase();
    $('pairPassword').value = '';
    $('code').value = '';
    const status = asked && await accepted(w, asked.request, await oldNumber(publicKey, code), mine);
    still(mine);
    if (!status) { await begin(asked ? t('Máy kia đã từ chối, hoặc hết giờ.') : WRONG()); return; }
    const who = { id: status.device, cert: status.cert, key };
    await keep(who);
    still(mine);
    me = who;
    askPassword();
  });
});

$('usePasskey').addEventListener('click', () => run((mine) => byPasskey(way, me, mine)));

$('reveal').addEventListener('change', () => { $('password').type = $('reveal').checked ? 'text' : 'password'; });

/** A new passkey is wanted, in place of the one there is. */
let fresh = false;
$('newPasskey').addEventListener('click', () => { fresh = $('login').reportValidity(); if (fresh) $('login').requestSubmit(); });

$('login').addEventListener('submit', (e) => {
  e.preventDefault();
  run(async (mine) => {
    say('');
    const w = way;
    const who = me;
    const password = $('password').value;
    // Before the password is looked at: browsers ask only right after a press.
    const remember = !$('rememberLine').hidden && $('remember').checked;
    const wanted = fresh;
    fresh = false;
    const key = remember ? await passkey.toRemember({ known: w.passkey === 'expired', who: who.id, fresh: wanted }, touch.signal) : null;
    still(mine);
    $('renew').hidden = key !== passkey.ASK;
    if (key === passkey.ASK) return;
    const about = await signIn(w, who, { password, ...(key && { remember: key }) }, mine);
    still(mine);
    if (!about) {
      // Removed there, or that computer was set up anew.
      const known = await w.known(who.id);
      still(mine);
      if (!known) { await removed(who, mine); return; }
      askPassword(WRONG());
      $('password').select();
      return;
    }
    $('password').value = '';
    if (key && about.remembered) passkey.remembered(key);
    await entered(w, who, about, mine);
    if (remember && !key) viewer?.tell(t('Chưa nhớ được thiết bị này: trình duyệt không tạo được passkey.'));
    else if (remember && !about.remembered) viewer?.tell(t('Máy kia đang giữ passkey khác của thiết bị này. Ở máy đó, tắt rồi bật lại Vân tay.'));
  });
});

const control = (w, who, about) => {
  say('');
  document.querySelector('main').hidden = true;
  $('session').hidden = false;
  $('name').textContent = about.computer;
  viewer = new Viewer(w, about, (reason) => run(async (mine) => {
    viewer = null;
    $('session').hidden = true;
    document.querySelector('main').hidden = false;
    $('computer').textContent = about.computer;
    say(reason);
    show('in');
    const there = await w.resume().catch(() => undefined);
    still(mine);
    if (there === null) {
      const known = await w.known(who.id).catch(() => true);
      still(mine);
      if (known) askPassword(reason);
      else await removed(who, mine);
    }
  }));
  window.lunaris = { stats: () => viewer?.stats() };
};

/** Has the computer at hand wake the one that was chosen, and leaves it. It is
 *  not controlled for that. */
const wakeNow = async (w, who, mine) => {
  const target = waking;
  busy(t('Đang bật {0}…', target.name));
  let hear = () => {};
  const line = await w.connect((text) => hear(text), () => {});
  const status = await others.ask(line, target.macs, (heard) => { hear = heard; });
  line.close();
  // (Not signed out: that would forget the passkey there. The session is this
  // page's alone and ends by itself.)
  still(mine);
  await begin(others.told(status, target.name, who.name));
};

const entered = async (w, who, about, mine) => {
  if (DIRECT) {
    // Where it is now, and the certificates to come.
    const now = readPlace({ n: who.name, p: about.port, a: about.addresses, h: about.hashes });
    const found = { ...who, ...(now ?? {}), ...others.readOthers(about) };
    await keep(found);
    still(mine);
    me = found;
    w.computer = found;
    who = found;
    if (waking) { await wakeNow(w, who, mine); return; }
  }
  if (!DIRECT) out('');
  leaving.get(who.place)?.();
  control(w, who, about);
};

$('go').addEventListener('click', () => run(async (mine) => {
  const w = way;
  const who = me;
  const about = await w.again();
  still(mine);
  if (about) await entered(w, who, about, mine);
  else askPassword();
}));

/** Signed out here, and the computer may not know yet: this page does not get
 *  itself in again (its cookie may still be good). */
const OUT = 'lm_out';
const out = (text) => { try { if (text === undefined) return localStorage.getItem(OUT); if (text) localStorage.setItem(OUT, text); else localStorage.removeItem(OUT); } catch { /* private window */ } return null; };
/** Computers being signed out of: what stops that. */
const leaving = new Map();
const NOT_OUT = () => t('Máy kia chưa nhận được lệnh đăng xuất. Để chắc chắn, đổi mật khẩu PhoLink ở máy đó.');

/** Signs out, tried for `time` at most, whatever the person does here
 *  meanwhile: over a way of its own, which nobody closes. Whether it got there. */
const signOut = async (w, time = 20000) => {
  // (A sign-in there after this one is not to be ended by it.)
  let over = false;
  const place = w.computer?.place;
  leaving.set(place, () => { over = true; });
  forgetOwed(w.computer?.id);
  const copy = () => Object.assign(Object.create(Object.getPrototypeOf(w)), w, { open: null, ready: false, over: false });
  const { token, about } = w;
  if (DIRECT && !token) return true;
  if (DIRECT) w.token = null;
  else out('1');
  const end = Date.now() + time;
  let done = false;
  while (!done && !over && Date.now() < end) {
    const own = copy();
    // (`logout` says nothing of whether it got there.)
    let there = false;
    if (DIRECT) Object.assign(own, { token, about, ask: async (op, fields) => { const answer = await w.constructor.prototype.ask.call(own, op, fields); there ||= op === 'logout'; return answer; } });
    const answer = own.logout().then((said) => (DIRECT ? there : said));
    done = !!await Promise.race([answer, new Promise((late) => setTimeout(late, 8000))]).catch(() => null);
    own.close();
    if (!done) await new Promise((go) => setTimeout(go, 1000));
  }
  if (!DIRECT && done) out('');
  return done;
};

$('out').addEventListener('click', () => run(async (mine) => {
  const w = way;
  busy(t('Đang đăng xuất…'));
  const done = await signOut(w);
  still(mine);
  if (DIRECT || !done) await begin(done ? '' : NOT_OUT());
  else location.reload();
}));
$('back').addEventListener('click', () => run(() => begin()));

const start = async (mine) => {
  if (!window.isSecureContext || !crypto.subtle) { say(t('Trình duyệt này không đủ an toàn để dùng.')); return; }
  // (Out of the address bar also where it cannot be opened.)
  const link = takeLink();
  if (DIRECT && !('WebTransport' in window)) { say(NO_LINKS()); return; }
  if (link) { await byLink(link, mine); return; }
  if (!DIRECT && out()) {
    busy(t('Đang đăng xuất…'));
    const done = await signOut(way, 5000);
    still(mine);
    await begin(done ? '' : NOT_OUT());
    return;
  }
  if (!DIRECT) {
    const about = await way.resume();
    still(mine);
    const who = about && await load();
    still(mine);
    if (who) { me = who; await entered(way, who, about, mine); return; }
    // Signed in, but what this browser was is gone (its data was cleared).
    if (about) { await signOut(way, 5000); still(mine); }
  }
  await begin();
};

const applyLanguage = () => {
  document.documentElement.lang = language();
  for (const e of document.querySelectorAll('[data-t]')) {
    e.dataset.tOrig ??= e.textContent;
    e.textContent = t(e.dataset.tOrig);
  }
  for (const e of document.querySelectorAll('[data-label]')) {
    e.dataset.labelOrig ??= e.dataset.label;
    e.title = t(e.dataset.labelOrig);
    e.setAttribute('aria-label', e.title);
  }
  $('lang').textContent = language() === 'vi' ? 'EN' : 'VI';
};
try {
  const saved = localStorage.getItem('lm_lang');
  if (saved === 'vi' || saved === 'en') speak(saved);
} catch { /* private window */ }
applyLanguage();
$('lang').addEventListener('click', () => {
  const next = language() === 'vi' ? 'en' : 'vi';
  speak(next);
  try { localStorage.setItem('lm_lang', next); } catch { /* private window */ }
  applyLanguage();
});
window.addEventListener('hashchange', () => { const link = takeLink(); if (link && !viewer) run((mine) => byLink(link, mine)); });
run(start);
