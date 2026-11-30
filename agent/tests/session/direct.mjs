// PhoLink's page on GitHub, as it will be there (its files put in the place of
// what the site serves), through a real browser; see run.sh.
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { createConnection } from 'node:net';
const [,, H, cdp, page] = process.argv;
const SITE = 'https://voidthrum.github.io';
const env = { PATH: process.env.PATH, HOME: H, XDG_RUNTIME_DIR: `${H}/run` };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ctl = (o) => new Promise((r) => { const k = createConnection(`${H}/cfg/control.sock`); let b = ''; k.on('data', (d) => { b += d; if (b.includes('\n')) { k.end(); r(JSON.parse(b)); } }); k.write(`${JSON.stringify(o)}\n`); });
const pass = spawn(`${H}/lm`, ['password', '--random', '--config', `${H}/cfg/agent_config.json`], { env });
let said = ''; pass.stdout.on('data', (d) => { said += d; }); await new Promise((r) => pass.on('close', r));
const pw = said.match(/Password: (\S+)/)[1];

const ws = new WebSocket((await (await fetch(`http://127.0.0.1:${cdp}/json/version`)).json()).webSocketDebuggerUrl);
await new Promise((r) => { ws.onopen = r; });
let n = 0; const wait = {}; const logs = [];
const c = (method, params = {}, sessionId = s) => new Promise((r) => { wait[++n] = r; ws.send(JSON.stringify({ id: n, method, params, sessionId })); });
const TYPES = { html: 'text/html; charset=utf-8', js: 'text/javascript; charset=utf-8', css: 'text/css; charset=utf-8' };
const asked = [];
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id) wait[d.id]?.(d);
  else if (d.method === 'Fetch.requestPaused') {
    asked.push(d.params.request.url);
    const name = new URL(d.params.request.url).pathname.replace('/pholink/', '') || 'index.html';
    c('Fetch.fulfillRequest', { requestId: d.params.requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: TYPES[name.split('.').pop()] }], body: readFileSync(`${page}/${name}`).toString('base64') });
  } else if (/exceptionThrown|Log.entryAdded|consoleAPICalled/.test(d.method)) logs.push(JSON.stringify(d.params).slice(0, 400));
};
let s;
const { targetInfos } = (await c('Target.getTargets')).result;
s = (await c('Target.attachToTarget', { targetId: targetInfos.find((t) => t.type === 'page').targetId, flatten: true })).result.sessionId;
for (const d of ['Page', 'Runtime', 'Log']) await c(`${d}.enable`);
// LIVE=1: the page as it is on GitHub now.
if (!process.env.LIVE) await c('Fetch.enable', { patterns: [{ urlPattern: `${SITE}/*` }] });
await c('Emulation.setDeviceMetricsOverride', { width: 1280, height: 720, deviceScaleFactor: 1, mobile: false });
for (const name of ['local-network-access', 'local-network', 'loopback-network']) await c('Browser.setPermission', { permission: { name }, setting: 'granted', origin: SITE }, undefined);
const ev = async (expression) => { const r = (await c('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })).result; return r.exceptionDetails ? `! ${JSON.stringify(r.exceptionDetails).slice(0, 300)}` : r.result?.value; };
const until = async (e, secs = 20) => { for (let i = 0; i < secs * 5; i++) { if (await ev(e) === true) return true; await sleep(200); } return false; };
const on = (id) => `!!document.getElementById('${id}') && !document.getElementById('${id}').hidden`;
const PICTURE = `(document.getElementById('video')?.videoWidth||0)>0 && document.getElementById('video').currentTime>0.2 && document.getElementById('state').textContent===''`;
const text = (id) => ev(`document.getElementById('${id}').textContent`);
const shot = async (name) => writeFileSync(`${H}/${name}.png`, Buffer.from((await c('Page.captureScreenshot')).result.data, 'base64'));
let bad = 0;
const check = (what, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', what, more); };
const open = async (url) => { await c('Page.navigate', { url: 'about:blank' }); await c('Page.navigate', { url }); };

await c('Page.addScriptToEvaluateOnNewDocument', { source: `window.used = null; window.fail = 0; window.tried = 0; const real = window.WebTransport; if (real) window.WebTransport = class extends real { createBidirectionalStream() { if (fail > 0) { fail--; tried++; window.failed = this; return Promise.reject(new Error('flapping')); } used = this; return super.createBidirectionalStream(); } };` });
await c('Storage.clearDataForOrigin', { origin: SITE, storageTypes: 'all' });
await open(`${SITE}/pholink/`);
check('nothing yet: says how to begin', await until(on('empty')));
check('what the page does is said in full, at the beginning', await until(`${on('guide')} && ${on('pitch')} && !(${on('about')})`)); await shot('home-empty');
const { link, error } = await ctl({ cmd: 'invite' });
check('a link', !!link, error ?? `${link?.length} characters`);
const t0 = Date.now();
await open(link);
check('the number', await until(on('check')), `${Date.now() - t0} ms`);
check('and in short later', await ev(`!(${on('guide')}) && !(${on('pitch')}) && ${on('about')}`)); await sleep(300); await shot('check');
check('the link is out of the address bar', await ev('location.hash') === '');
check('GitHub is not told what the link says', asked.every((u) => !u.includes('#') && !u.includes('?')));
const { pending } = await ctl({ cmd: 'pending' });
check('the same number on both', await text('number') === pending?.check);
await ctl({ cmd: 'answer', check: pending.check, accept: true });
check('in, without a password', await until(PICTURE), await text('state'));
check('nothing of it is over the picture', await ev(`[[10,10],[640,700],[1270,400]].every(([x,y])=>!!document.elementFromPoint(x,y).closest('#session'))&&document.documentElement.scrollHeight<=innerHeight`)); await sleep(500); await shot('session');
const told = (await ctl({ cmd: 'status' })).notices; check('the person there is told, with the address', told.length >= 1 && told.at(-1).minutes === 0 && told.at(-1).address === pending.address, JSON.stringify(told));
await ev(`document.getElementById('menuButton').click()`); await sleep(300); await shot('menu');
await ev(`document.getElementById('menuButton').click()`);
console.log(await ev('lunaris.stats().then(JSON.stringify)'));
await ev(`document.getElementById('leave').click()`);
check('left', await until(on('in')), await text('message')); await shot('left');
await ev(`document.getElementById('go').click()`);
check('again, without a password', await until(PICTURE));
await open(link);
check('the link works once', await until(`document.getElementById('message').textContent!==''`), await text('message'));
await open(`${SITE}/pholink/`);
check('the computer is in the list', await until(`document.querySelectorAll('#computers li').length===1`)); await shot('home');
await ev(`document.querySelector('#computers button').click()`);
check('the password is asked', await until(on('login'))); await sleep(300); await shot('login');
const login = (p) => ev(`document.getElementById('password').value=${JSON.stringify(p)};document.getElementById('login').requestSubmit()`);
await login('not-the-password');
check('a wrong one is said to be', await until(`document.getElementById('message').textContent!==''`), await text('message'));
await login(pw);
check('in by the password', await until(PICTURE));
// Seen by the computer: text, as a phone's keyboard sends it.
await ev(`(()=>{const k=document.getElementById('typing');document.getElementById('keys').click();k.value+='ab';k.dispatchEvent(new InputEvent('input'));})()`); await sleep(500);
check('text arrives', /KeyPress.*\n[^]*KeyPress/.test(readFileSync(`${H}/events`, 'utf8').split('\n').slice(-12).join('\n')));
// The very pixel, all over the screen.
const lines = () => readFileSync(`${H}/events`, 'utf8').trim().split('\n');
let off = 0; const seenAt = [];
for (const [x, y] of [[1, 1], [333, 77], [500, 500], [641, 359], [1000, 600], [1279, 719], [777, 444]]) {
  await c('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }); await sleep(120);
  const at = lines().filter((l) => / Motion /.test(l)).pop().split(' ').slice(2, 4).map(Number);
  seenAt.push(`${x},${y}:${at}`); if (at[0] !== x || at[1] !== y) off++;
}
check('the pointer is where it is, to the pixel', off === 0, seenAt.join(' '));
// Keys still go to the computer after the menu was opened with the mouse.
await ev(`document.getElementById('video').focus()`);
const box = await ev(`(()=>{const r=document.getElementById('menuButton').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
for (const type of ['mousePressed', 'mouseReleased']) await c('Input.dispatchMouseEvent', { type, x: box[0], y: box[1], button: 'left', clickCount: 1 });
await sleep(200); const opened = await ev(on('menu')); const from = lines().length;
await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 });
await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await sleep(300);
check('keys work with the menu open', opened && lines().slice(from).some((l) => / KeyPress .* z$/.test(l)));
for (const type of ['mousePressed', 'mouseReleased']) await c('Input.dispatchMouseEvent', { type, x: box[0], y: box[1], button: 'left', clickCount: 1 });
// Another quality, how long that takes.
const times = [];
for (const q of ['sharp', 'auto', 'sharp', 'auto']) {
  await sleep(1500);
  const t1 = Date.now();
  await ev(`(()=>{const q=document.getElementById('quality');q.value='${q}';q.dispatchEvent(new Event('change'))})()`);
  await sleep(50); await until(PICTURE); times.push(Date.now() - t1);
}
console.log('another quality after ms', times.join(' '));
// The chat, both ways.
await ev(`document.getElementById('chatButton').click()`); check('chat: opens', await until(on('chat'))); await shot('chat');
await ev(`(()=>{const x=document.getElementById('chatText');x.value='xin chào <b>';document.getElementById('chatForm').requestSubmit()})()`);
await sleep(400); const lines1 = (await ctl({ cmd: 'chat_lines', after: 0 })).lines;
check('chat: arrives at the computer', lines1.length === 1 && lines1[0].text === 'xin chào <b>' && !lines1[0].here, JSON.stringify(lines1));
check('chat: nobody is at the window there, and that is said', await until(`document.getElementById('chatNote').textContent!==''`, 3), await text('chatNote'));
await ev(`document.getElementById('chatClose').click()`);
await ctl({ cmd: 'chat', text: '<i>hello</i>', to: (await ctl({ cmd: 'status' })).chat_with });
check('chat: an answer is shown as unread, as text', await until(`document.querySelector('#chatButton .unread').textContent==='1'`, 3) && await ev(`!document.querySelector('#chatLines i') && document.getElementById('chatLines').textContent.includes('<i>hello</i>')`));
const typedBefore = readFileSync(`${H}/events`, 'utf8').split('\n').length;
await ev(`document.getElementById('chatButton').click()`); await ev(`document.getElementById('chatText').focus()`);
await c('Input.dispatchKeyEvent', { type: 'keyDown', code: 'KeyQ', key: 'q', text: 'q', windowsVirtualKeyCode: 81 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyQ', key: 'q', windowsVirtualKeyCode: 81 }); await sleep(300);
check('chat: what is typed there goes nowhere else', await ev(`document.getElementById('chatText').value`) === 'q' && !readFileSync(`${H}/events`, 'utf8').split('\n').slice(typedBefore - 1).some((l) => / Key/.test(l)));
await ev(`document.getElementById('chatText').value='';document.getElementById('chatClose').click()`);
// The network goes, and is not quite back at the first tries.
await ev(`fail = 2; used.close()`);
check('a connection that is lost is said to be', await until(`document.getElementById('state').textContent!==''`, 5), await text('state'));
check('comes back by itself, without a password', await until(PICTURE) && await ev('tried') === 2 && await ev(`!document.getElementById('session').hidden`), await text('message'));
check('what was of no use is closed', await ev(`Promise.race([failed.closed.then(() => true, () => true), new Promise((r) => setTimeout(r, 1500, false))])`));
// A browser that refuses what it is offered.
await ev(`(()=>{window.wasSet=RTCPeerConnection.prototype.setRemoteDescription;RTCPeerConnection.prototype.setRemoteDescription=function(){return Promise.reject(new Error('refused'))};const q=document.getElementById('quality');q.dispatchEvent(new Event('change'))})()`);
check('a format that is refused is said to be', await until(`document.getElementById('state').textContent.length>20`), await text('state'));
await ev(`RTCPeerConnection.prototype.setRemoteDescription=window.wasSet`); await sleep(1500);
await ev(`document.getElementById('quality').dispatchEvent(new Event('change'))`);
check('and the next one works', await until(PICTURE));
// Copy and paste, turned on at the computer: from the next connection on.
for (const name of ['clipboard-read', 'clipboard-write']) await c('Browser.setPermission', { permission: { name }, setting: 'granted', origin: SITE }, undefined);
await ctl({ cmd: 'clipboard', on: true });
await ev(`document.getElementById('leave').click()`); await until(on('in'));
await ev(`document.getElementById('go').click()`); await until(PICTURE); await sleep(500);
await c('Page.bringToFront');
console.log('clipboard here:', await ev(`document.getElementById('video').focus();navigator.clipboard.writeText('from the browser').then(()=>navigator.clipboard.readText()).then((t)=>t+' focus '+document.hasFocus())`));
const seen = readFileSync(`${H}/events`, 'utf8').split('\n').length;
const press = (type, code, key, vk, modifiers) => c('Input.dispatchKeyEvent', { type, code, key, windowsVirtualKeyCode: vk, modifiers });
// As fast as a person never is: Ctrl must not overtake the V.
await press('rawKeyDown', 'ControlLeft', 'Control', 17, 2); await press('rawKeyDown', 'KeyV', 'v', 86, 2);
await press('keyUp', 'KeyV', 'v', 86, 2); await press('keyUp', 'ControlLeft', 'Control', 17, 0); await sleep(700);
const keys = readFileSync(`${H}/events`, 'utf8').split('\n').slice(seen - 1).filter((l) => /^\S+ Key/.test(l)).map((l) => { const p = l.split(' '); return `${p[1]} ${p.at(-1)}`; }).join(', ');
check('Ctrl+V arrives in order', keys === 'KeyPress Control_L, KeyPress v, KeyRelease v, KeyRelease Control_L', keys);
let clip = ''; try { clip = readFileSync(`${H}/clip`, 'utf8'); } catch { /* nothing pasted */ }
check('what was copied is there', clip === 'from the browser', clip);
await ctl({ cmd: 'disconnect' });
check('ended at the computer: password asked', await until(on('login')), await text('message'));
await login(pw);
check('in once more', await until(PICTURE));
// ---- A phone ----
await c('Emulation.setDeviceMetricsOverride', { width: 412, height: 915, deviceScaleFactor: 2, mobile: true });
await c('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
await open(`${SITE}/pholink/`);
await until(`document.querySelectorAll('#computers li').length===1`); await ev(`document.querySelector('#computers button').click()`); await until(on('login')); await login(pw);
check('phone: in', await until(PICTURE)); await sleep(500);
const shown = (id) => ev(`(()=>{const e=document.getElementById('${id}');const r=e.getBoundingClientRect();return getComputedStyle(e).display!=='none'&&r.width>0&&r.height>0&&r.bottom<=innerHeight+1&&r.right<=innerWidth+1})()`);
for (const id of ['phoneLeave', 'settings', 'keys', 'phoneChat', 'touchMode', 'phoneSound', 'statsButton', 'more', 'hideFooter', 'pointer']) check(`phone: ${id} is there`, await shown(id));
// Seen, not only said to be there: a picture without it and one with it.
const seen2 = async () => {
  const cut = async () => (await c('Page.captureScreenshot', { clip: await ev(`(()=>{const r=document.getElementById('pointerImage').getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height,scale:1}})()`) })).result.data;
  const rect = await ev(`(()=>{const r=document.getElementById('pointerImage').getBoundingClientRect();return r.width>0})()`);
  if (!rect) return false;
  const pixels = (png) => ev(`(async()=>{const b=await createImageBitmap(new Blob([Uint8Array.from(atob('${png}'),(x)=>x.charCodeAt(0))],{type:'image/png'}));const k=document.createElement('canvas');k.width=b.width;k.height=b.height;const g=k.getContext('2d');g.drawImage(b,0,0);const d=g.getImageData(0,0,b.width,b.height).data;let dark=0;for(let i=0;i<d.length;i+=4)if(d[i]+d[i+1]+d[i+2]<60)dark++;return dark})()`);
  // (The pointer of the screen here is black; what is under it is not.)
  return await pixels(await cut()) > 10;
};
check('phone: the bar for a mouse is not', !await shown('bar'));
await shot('phone');
check('phone: the pointer is seen, upright', await seen2());
const now = () => readFileSync(`${H}/events`, 'utf8').trim().split('\n');
const moved = () => now().filter((l) => / Motion /.test(l)).pop().split(' ').slice(2, 4).map(Number);
const since = (n) => now().slice(n).filter((l) => !/ Motion /.test(l)).map((l) => { const p = l.split(' '); return `${p[1]} ${/Key/.test(p[1]) ? p.at(-1) : p[4]}`; }).join(', ');
const touch = (type, ...p) => c('Input.dispatchTouchEvent', { type, touchPoints: p.map(([x, y], id) => ({ x, y, id })) });
const drag = async (from, to) => { await touch('touchStart', from); for (let i = 1; i <= 5; i++) { await touch('touchMove', [from[0] + ((to[0] - from[0]) * i) / 5, from[1] + ((to[1] - from[1]) * i) / 5]); await sleep(20); } await touch('touchEnd'); await sleep(250); };
const tap = async (p, hold = 40) => { await touch('touchStart', p); await sleep(hold); await touch('touchEnd'); };
await drag([200, 450], [120, 430]); const p1 = moved();
await drag([120, 450], [180, 450]); const p2 = moved();
check('phone: dragging moves the pointer, from where it is', p2[0] > p1[0] + 100 && Math.abs(p2[1] - p1[1]) < 6, `${p1} then ${p2}`);
const drawn = await ev(`(()=>{const r=document.getElementById('pointer').getBoundingClientRect(),v=document.getElementById('video').getBoundingClientRect();return [(r.left-v.left)/v.width*1280]})()`);
check('phone: the pointer is drawn where it is', Math.abs(drawn[0] - p2[0]) < 25, `${drawn[0].toFixed(0)} for ${p2[0]}`);
let n0 = now().length; await tap([300, 300]); await sleep(300);
check('phone: a tap clicks at the pointer, not at the finger', since(n0) === 'ButtonPress 1, ButtonRelease 1' && Math.abs(moved()[0] - p2[0]) < 3, `${since(n0)} at ${moved()}`);
await sleep(500); n0 = now().length; await tap([300, 300], 650); await sleep(200);
check('phone: a long press is the right button', since(n0) === 'ButtonPress 3, ButtonRelease 3', since(n0));
await sleep(400); n0 = now().length; await tap([300, 300]); await sleep(60); await drag([300, 300], [240, 300]);
check('phone: tap, then drag', since(n0) === 'ButtonPress 1, ButtonRelease 1, ButtonPress 1, ButtonRelease 1', since(n0));
await sleep(500); n0 = now().length;
await touch('touchStart', [150, 400], [250, 400]); for (let i = 1; i <= 6; i++) { await touch('touchMove', [150, 400 - i * 12], [250, 400 - i * 12]); await sleep(20); } await touch('touchEnd'); await sleep(250);
check('phone: two fingers scroll', /^(ButtonPress 5, ButtonRelease 5(, )?)+$/.test(since(n0)), since(n0));
await touch('touchStart', [180, 450], [230, 450]); for (let i = 1; i <= 6; i++) { await touch('touchMove', [180 - i * 12, 450], [230 + i * 12, 450]); await sleep(20); } await touch('touchEnd'); await sleep(200);
check('phone: pinching zooms', /scale\([23]/.test(await ev(`document.getElementById('video').style.transform`)), await ev(`document.getElementById('video').style.transform`));
await shot('phone-zoom');
check('phone: the pointer is seen, zoomed', await seen2());
await ev(`document.getElementById('more').click()`); await sleep(300); await shot('phone-sheet');
await ev(`document.getElementById('resetZoom').click()`); check('phone: back to its size', await ev(`document.getElementById('video').style.transform`) === '');
// Keys a phone has not.
await ev(`document.getElementById('keys').click()`); await sleep(300);
check('phone: the keys are above the keyboard', await shown('hideKeys') && !await shown('phoneLeave')); await shot('phone-keys');
const key = (label) => ev(`[...document.getElementById('keysRow').children].find((b)=>b.textContent==='${label}').click()`);
n0 = now().length; await key('Esc'); await key('F5'); await sleep(250);
check('phone: Esc and F5', since(n0) === 'KeyPress Escape, KeyRelease Escape, KeyPress F5, KeyRelease F5', since(n0));
n0 = now().length; await key('Ctrl'); await ev(`(()=>{const k=document.getElementById('typing');k.value+='c';k.dispatchEvent(new InputEvent('input'));})()`); await sleep(300);
check('phone: Ctrl, then C', since(n0) === 'KeyPress Control_L, KeyPress c, KeyRelease c, KeyRelease Control_L', since(n0));
check('phone: Ctrl is for one key', await ev(`![...document.getElementById('keysRow').children].some((b)=>b.getAttribute('aria-pressed')==='true')`));
await ev(`document.getElementById('hideKeys').click()`); await sleep(200); check('phone: the keyboard goes', await shown('phoneLeave'));
// The other way: where the finger is.
await ev(`document.getElementById('touchMode').click()`); await ev(`document.getElementById('above').checked && document.getElementById('above').click()`);
const spot = await ev(`(()=>{const r=document.getElementById('video').getBoundingClientRect();const h=r.width*720/1280;return [r.left+r.width/4, r.top+(r.height-h)/2+h/2]})()`);
n0 = now().length; await tap(spot); await sleep(300);
check('phone: direct, the click is where the finger is', since(n0) === 'ButtonPress 1, ButtonRelease 1' && Math.abs(moved()[0] - 320) < 4 && Math.abs(moved()[1] - 360) < 4, `${since(n0)} at ${moved()}`);
check('phone: direct, no pointer is drawn', !await shown('pointer'));
await ev(`document.getElementById('touchMode').click()`);
await ev(`document.getElementById('statsButton').click()`); await sleep(2300);
check('phone: the numbers', /FPS/.test(await text('stats')), await text('stats'));
await ev(`document.getElementById('statsButton').click()`);
await ev(`document.getElementById('hideFooter').click()`); check('phone: the bar goes and comes back', !await shown('phoneLeave') && await shown('pull')); await ev(`document.getElementById('pull').click()`);
check('phone: there it is', await shown('phoneLeave'));
await c('Emulation.setDeviceMetricsOverride', { width: 915, height: 412, deviceScaleFactor: 2, mobile: true }); await sleep(400); await shot('phone-wide');
check('phone: the pointer is seen, on its side', await seen2());
check('phone: also on its side', await shown('phoneLeave') && await shown('pointer'));
await ev(`document.getElementById('phoneLeave').click()`); check('phone: left', await until(on('in')));
await c('Emulation.setTouchEmulationEnabled', { enabled: false });
await c('Emulation.setDeviceMetricsOverride', { width: 1280, height: 720, deviceScaleFactor: 1, mobile: false });
// Its address changed: what the browser remembers is of no use.
const stored = (change) => ev(`(async () => { const b = await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onsuccess = () => r(o.result); }); const s = b.transaction('device', 'readwrite').objectStore('device'); const all = await new Promise((r) => { const q = s.getAll(); q.onsuccess = () => r(q.result); }); ${change} b.close(); return all.map((m) => m.addresses.join()).join(';'); })()`);
await stored(`for (const m of all) s.put({ ...m, addresses: ['192.0.2.1'] }, m.place);`);
const { link: address } = await ctl({ cmd: 'address' });
const decoded = JSON.parse(Buffer.from(address.split('#')[1], 'base64url'));
check('the link to the new address has no secret', !('s' in decoded));
// Somebody else's idea of where it is: not kept, since nobody is there.
await open(`${SITE}/pholink/#${Buffer.from(JSON.stringify({ ...decoded, a: ['192.0.2.7'] })).toString('base64url')}`);
await until(`document.getElementById('message').textContent!==''`, 15);
check('an address where it is not is not kept', await stored('') === '192.0.2.1', await stored(''));
await open(`${SITE}/pholink/#${Buffer.from(JSON.stringify({ ...decoded, h: ['ab'.repeat(32)] })).toString('base64url')}`);
check('a computer this browser is not paired with is said to be', await until(`document.getElementById('message').textContent!==''`), await text('message'));
await open(address);
check('the new address: the password is asked', await until(on('login')), await text('message'));
await login(pw);
check('and in, with no yes at the computer', await until(PICTURE));
check('still one device there', (await ctl({ cmd: 'devices' })).devices.length === 1);
const again = (await ctl({ cmd: 'invite' })).link;
await open(`${SITE}/pholink/`);
await open(again);
await until(on('check'));
await ctl({ cmd: 'answer', check: (await ctl({ cmd: 'pending' })).pending.check, accept: true });
check('paired again', await until(PICTURE), `${await text('message')} ${await text('state')}`);
for (const d of (await ctl({ cmd: 'devices' })).devices.slice(0, 1)) await ctl({ cmd: 'revoke', id: d.id });
await open(`${SITE}/pholink/`);
check('once in the list', await until(`document.querySelectorAll('#computers li').length===1`));
await ev(`document.querySelector('#computers button').click()`); await until(on('login')); await login(pw);
check('and in', await until(PICTURE));
const { devices } = await ctl({ cmd: 'devices' });
await ctl({ cmd: 'revoke', id: devices[0].id });
check('removed there: said so, and out of the list', await until(on('home')) && await ev(`document.querySelectorAll('#computers li').length===0`), await text('message'));
await shot('removed');
const other = JSON.parse(Buffer.from((await ctl({ cmd: 'invite' })).link.split('#')[1], 'base64url'));
await open(`${SITE}/pholink/#${Buffer.from(JSON.stringify({ ...other, h: ['00'.repeat(32)] })).toString('base64url')}`);
check('another certificate: not connected', await until(`document.getElementById('message').textContent!==''`, 30) && !(await ctl({ cmd: 'pending' })).pending, await text('message'));
await open(`${SITE}/pholink/#broken`);
check('a broken link is said to be', await until(`document.getElementById('message').textContent!==''`), await text('message'));
console.log('CONSOLE', logs.join('\n'));
console.log(bad ? `${bad} FAILED` : 'all ok');
process.exit(bad ? 1 : 0);
