// PhoLink's page on GitHub, as it will be there (its files put in the place of
// what the site serves), through a real browser; see run.sh.
import { spawn } from 'node:child_process';
import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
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

await c('Page.addScriptToEvaluateOnNewDocument', { source: `window.channels = {}; const peer = window.RTCPeerConnection; window.RTCPeerConnection = class extends peer { constructor(...a) { super(...a); window.channels = {}; this.addEventListener('datachannel', (e) => { window.channels[e.channel.label] = e.channel; }); } }; window.used = null; window.fail = 0; window.tried = 0; const real = window.WebTransport; if (real) window.WebTransport = class extends real { createBidirectionalStream() { if (fail > 0) { fail--; tried++; window.failed = this; return Promise.reject(new Error('flapping')); } used = this; return super.createBidirectionalStream(); } };` });
const agree = () => ev(`document.getElementById('agree').click()`);
const stored0 = () => ev(`(async()=>{const b=await new Promise(r=>{const o=indexedDB.open('pholink',1);o.onupgradeneeded=()=>o.result.createObjectStore('device');o.onsuccess=()=>r(o.result)});const n=await new Promise(r=>{const q=b.transaction('device').objectStore('device').count();q.onsuccess=()=>r(q.result)});b.close();return n})()`);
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
check('the same number on both', await text('number') === pending?.check && /^[0-9]{6}$/.test(pending.check));
check('the link says how it is paired', JSON.parse(Buffer.from(link.split('#')[1], 'base64url')).v === 2);
await ctl({ cmd: 'answer', check: pending.check, accept: true });
check('the person says that the numbers are the same, and only then is it kept', await until(on('agree')) && await stored0() === 0); await shot('agree'); await sleep(300);
await agree(); check('in, without a password', await until(PICTURE), await text('state'));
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
// ---- Send keys ----
const sent = (n) => lines().slice(n).filter((l) => / Key/.test(l)).map((l) => { const p = l.split(' '); return `${p[1] === 'KeyPress' ? '+' : '-'}${p.at(-1)}`; }).join(' ');
const inMenu = (label) => ev(`(()=>{const b=[...document.querySelectorAll('#send button')].find((x)=>x.textContent==='${label}'&&!x.closest('[hidden]'));if(!b)return false;b.click();return true})()`);
await ev(`document.getElementById('keysButton').click()`); check('send keys: opens', await until(on('send'))); await sleep(200); await shot('send-keys');
for (const [label, keys] of [['Ctrl+Alt+T', '+Control_L +Alt_L +t -t -Alt_L -Control_L'], ['Ctrl+C', '+Control_L +c -c -Control_L'], ['F5', '+F5 -F5'], ['Esc', '+Escape -Escape'], ['Ctrl+Shift+Esc', '+Control_L +Shift_L +Escape -Escape -Shift_L -Control_L'], ['Win+D', '+Super_L +d -d -Super_L'], ['PrtSc', '+Print -Print'], ['Alt+F2', '+Alt_L +F2 -F2 -Alt_L'], ['Caps Lock', '+Caps_Lock -Caps_Lock'], ['Caps Lock', '+Caps_Lock -Caps_Lock']]) {
  const from = lines().length; const there = await inMenu(label); await sleep(250);
  check(`send keys: ${label}, in order and let go`, there && sent(from) === keys, sent(from));
}
for (const [label, keys] of [['Alt+F4', '+Alt_L +F4 -F4 -Alt_L'], ['Ctrl+Alt+Del', '+Control_L +Alt_L +Delete -Delete -Alt_L -Control_L']]) {
  const from = lines().length; await inMenu(label); await sleep(250); const first = sent(from); await inMenu(label); await sleep(250);
  check(`send keys: ${label} asks first`, first === '' && sent(from) === keys, `${first} | ${sent(from)}`);
}
let n1 = lines().length;
await ev(`(()=>{for(const b of document.querySelectorAll('#sendMods button'))if(['Ctrl','Shift'].includes(b.textContent))b.click();const k=document.getElementById('sendKey');k.value=[...k.options].find((o)=>o.textContent==='K').value;k.dispatchEvent(new Event('change'))})()`);
await ev(`document.getElementById('sendGo').click()`); await sleep(250);
check('send keys: one that is put together', sent(n1) === '+Control_L +Shift_L +K -K -Shift_L -Control_L' || sent(n1) === '+Control_L +Shift_L +k -k -Shift_L -Control_L', sent(n1));
n1 = lines().length; await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await sleep(250);
check('send keys: what is typed in the menu goes nowhere', sent(n1) === '', sent(n1));
await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'Escape', key: 'Escape', windowsVirtualKeyCode: 27 }); await sleep(200);
check('send keys: Escape closes it, and is not sent', !await ev(on('send')) && sent(n1) === '');
n1 = lines().length; await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await sleep(250);
check('send keys: afterwards keys go to the computer, none is stuck', sent(n1) === '+z -z', sent(n1));
// ---- A screen that went dark ----
const light = () => ev(`(()=>{const v=document.getElementById('video'),k=document.createElement('canvas');k.width=64;k.height=36;const g=k.getContext('2d');g.drawImage(v,0,0,64,36);const d=g.getImageData(0,0,64,36).data;let m=0;for(let i=0;i<d.length;i+=4)m=Math.max(m,d[i],d[i+1],d[i+2]);return m})()`);
const dark = async () => { const p = spawn('python3', ['-I', new URL('blank.py', import.meta.url).pathname], { env: { PATH: process.env.PATH, DISPLAY: ':99' }, stdio: 'ignore' }); p.over = false; p.on('exit', () => { p.over = true; }); for (let i = 0; i < 40 && await light() > 24; i++) await sleep(200); return p; };
await ev(`window.samePage = true`);
let blank = await dark();
check('dark: the picture is black', await light() <= 24);
check('dark: and lighting it is offered', await until(`${on('offer')} && ${on('offerWake')}`, 12), await text('offerText')); await shot('dark');
await ev(`document.getElementById('offerWake').click()`);
check('dark: one press, and the screen is lit', await until(`document.getElementById('offer').hidden`, 20) && blank.over && await light() > 40, `${await light()}`);
check('dark: with a picture anew, no page and no password anew', await until(PICTURE) && await ev('samePage === true') && await ev(`!document.getElementById('session').hidden`), await text('state')); await shot('lit');
// From the menu, before anything is offered.
blank = await dark(); n1 = lines().length;
await ev(`document.getElementById('keysButton').click()`); await ev(`document.getElementById('sendWake').click()`);
check('dark: from the menu', await until(`document.getElementById('offer').hidden`, 20) && await (async () => { for (let i = 0; i < 50 && !blank.over; i++) await sleep(100); return blank.over; })() && await until(PICTURE) && await light() > 40);
check('dark: nothing but Shift is pressed for it', !/[+-](?!Shift_L)/.test(sent(n1)), sent(n1));
// No picture at all: no channel to press a key over, so the computer does it.
await sleep(1500); blank = await dark();
await ev(`(()=>{window.wasSet2=RTCPeerConnection.prototype.setRemoteDescription;RTCPeerConnection.prototype.setRemoteDescription=function(){return Promise.reject(new Error('refused'))};document.getElementById('quality').dispatchEvent(new Event('change'))})()`);
check('dark: without a picture it is offered, too', await until(`${on('offer')} && ${on('offerWake')}`, 15), await text('offerText'));
check('dark: still dark', !blank.over);
await ev(`RTCPeerConnection.prototype.setRemoteDescription=window.wasSet2`); await sleep(1200);
await ev(`document.getElementById('offerWake').click()`);
check('dark: lit by the computer itself', await (async () => { for (let i = 0; i < 100 && !blank.over; i++) await sleep(100); return blank.over; })());
check('dark: and the picture is there', await until(PICTURE) && await light() > 40 && await ev('samePage === true'), await text('state'));
// Dark for good: it ends by itself, and says what else there is.
blank = spawn('python3', ['-I', '-c', "import tkinter as tk\nr=tk.Tk();r.overrideredirect(True);r.geometry('1280x720+0+0');tk.Canvas(r,width=1280,height=720,bg='black',highlightthickness=0,cursor='none').pack();r.mainloop()"], { env: { PATH: process.env.PATH, DISPLAY: ':99' }, stdio: 'ignore' });
for (let i = 0; i < 40 && await light() > 24; i++) await sleep(200);
await ev(`document.getElementById('keysButton').click()`); await ev(`document.getElementById('sendWake').click()`);
check('dark: for good, it gives up and says so', await until(`!document.getElementById('offer').classList.contains('busy') && /F5/.test(document.getElementById('offerText').textContent)`, 45), await text('offerText')); await shot('dark-for-good');
blank.kill(); await ev(`document.getElementById('offerClose').click()`); await sleep(1500);
n1 = lines().length; await ev(`document.getElementById('keysButton').click()`); await ev(`document.getElementById('sendAgain').click()`);
check('reconnect: in place', await until(PICTURE) && await ev('samePage === true') && await light() > 40);
await ev(`document.getElementById('video').focus()`);
// ---- The terminal: a real shell ----
const said2 = () => ev(`[...document.querySelectorAll('#termHost .xterm-rows > div')].map((d)=>d.textContent.replace(/\u00a0/g,' ').trimEnd()).join(String.fromCharCode(10))`);
const sees = async (what, secs = 10) => { for (let i = 0; i < secs * 5; i++) { if (what.test(await said2())) return true; await sleep(200); } return false; };
const typeIn = async (t) => { await ev(`document.querySelector('#termHost textarea').focus()`); await c('Input.insertText', { text: t }); await c('Input.dispatchKeyEvent', { type: 'keyDown', code: 'Enter', key: 'Enter', text: '\r', windowsVirtualKeyCode: 13 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'Enter', key: 'Enter', windowsVirtualKeyCode: 13 }); };
const running = (pid) => { try { return !/\) Z /.test(readFileSync(`/proc/${pid}/stat`, 'utf8')); } catch { return false; } };
const gone = async (pid) => { for (let i = 0; i < 30; i++) { if (!running(pid)) return true; await sleep(200); } return false; };
const me = (await ctl({ cmd: 'status' })).devices.find((d) => d.control);
check('terminal: a device has none', me.terminal === 'off' && (await ctl({ cmd: 'status' })).terminal_supported === true);
await ev(`document.getElementById('terminalButton').click()`); await sleep(500);
check('terminal: off, and how it is allowed is said', await ev(on('termNotice')), await text('termWhat')); await shot('term-off');
check('terminal: not while somebody is in control', !!(await ctl({ cmd: 'terminal_allow', id: me.id, mode: 'always' })).error);
await ev(`document.getElementById('termHide').click();document.getElementById('leave').click()`); await until(on('in')); await sleep(800);
check('terminal: allowed at the computer', (await ctl({ cmd: 'terminal_allow', id: me.id, mode: 'always' })).ok === true);
await ev(`document.getElementById('go').click()`); check('terminal: in again', await until(PICTURE)); await sleep(300);
const t3 = Date.now(); await ev(`document.getElementById('terminalButton').click()`);
check('terminal: opens', await until(`document.getElementById('termState').textContent!==''`), `${Date.now() - t3} ms, ${await text('termWhat')}`);
await sleep(700); const evBefore = lines().length;
await typeIn('echo "pid=$$" "tag=${#PHOLINK_TERMINAL}" "uid=$(id -u)"; printf "\\033[31mred\\033[0m tiếng Việt ─┐\\n"');
check('terminal: a shell answers', await sees(/pid=\d+ tag=32 uid=[1-9]/) && await sees(/red tiếng Việt ─┐/)); await shot('term');
const pid = (await said2()).match(/pid=(\d+)/)?.[1];
check('terminal: what is typed there goes nowhere else', !lines().slice(evBefore).some((l) => / Key/.test(l)));
const here = await ctl({ cmd: 'status' });
check('terminal: the person there is told', here.terminal?.attached === true && here.notices.some((x) => x.terminal), JSON.stringify(here.terminal));
check('terminal: and sees what is on it', (await ctl({ cmd: 'terminal_screen' })).text.includes('tiếng Việt ─┐'));
const t4 = Date.now(); await typeIn('seq 1 200000; echo do""ne');
check('terminal: much output comes through', await sees(/done/, 40) && await sees(/200000/), `${Date.now() - t4} ms`);
await typeIn(`setsid nohup sh -c 'trap "" HUP TERM; sleep 987' >/dev/null 2>&1 & sleep 0.3; echo bg=$(pgrep -f 'sleep 98[7]' | head -1)`);
await sees(/bg=\d+/); const bg = (await said2()).match(/bg=(\d+)/)?.[1];
await ev(`used.close()`); check('terminal: a lost connection is said', await until(`document.getElementById('termNotice').hidden===false`, 5), await text('termWhat'));
check('terminal: and found again, the same shell', await until(`document.getElementById('termState').textContent!==''`, 20) && running(pid)); await sleep(800);
await typeIn('echo again=$$'); check('terminal: it goes on', await sees(new RegExp(`again=${pid}`))); await shot('term-again');
check('terminal: what it started in the background runs', !!bg && running(bg), `${bg}`);
await ev(`document.getElementById('termEnd').click()`);
check('terminal: ended, with all it started', await gone(pid) && await gone(bg), await text('termWhat'));
await sleep(3000); await ev(`document.getElementById('termAgain').click()`); await until(`document.getElementById('termState').textContent!==''`); await sleep(700);
await typeIn('clear; echo pid=$$'); await sees(/pid=\d+/); const pid2 = (await said2()).match(/pid=(\d+)/)?.[1];
check('terminal: a new one', !!pid2 && pid2 !== pid && running(pid2));
await ctl({ cmd: 'disconnect' }); check('terminal: Disconnect kills it', await gone(pid2));
// (Under a session the last sign-in is not hidden.)
const OUT = `document.getElementById('session').hidden && ${on('login')}`;
check('terminal: and the password is asked', await until(OUT)); await login(pw); check('terminal: in', await until(PICTURE));
await ev(`document.getElementById('terminalButton').click()`); await until(`document.getElementById('termState').textContent!==''`); await sleep(700);
await typeIn('clear; echo pid=$$'); await sees(/pid=\d+/); const pid3 = (await said2()).match(/pid=(\d+)/)?.[1];
await ctl({ cmd: 'terminal_allow', id: me.id, mode: 'off' }); check('terminal: turned off there, it ends', !!pid3 && await gone(pid3));
await ctl({ cmd: 'disconnect' }); await until(OUT); await ctl({ cmd: 'terminal_allow', id: me.id, mode: 'ask' }); await login(pw); await until(PICTURE);
await ev(`document.getElementById('terminalButton').click()`); check('terminal: asked for, and nobody is there', await until(`${on('termNotice')} && !document.getElementById('termAgain').hidden`), await text('termWhat'));
await ev(`document.getElementById('termHide').click()`); await ctl({ cmd: 'terminal_allow', id: me.id, mode: 'off' });
// ---- A passkey, of an authenticator that is made up ----
await c('WebAuthn.enable');
const authenticator = async () => (await c('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } })).result.authenticatorId;
let finger = await authenticator();
const allow = (o) => ctl({ cmd: 'passkey_allow', id: me.id, on: o });
const state = async () => (await ctl({ cmd: 'devices' })).devices.find((d) => d.id === me.id).passkey.state;
// (As the person does: a press, which the browser wants to see.)
const pressOn = async (id) => { const [x, y] = await ev(`(()=>{const e=document.getElementById('${id}');e.scrollIntoView({block:'center'});const r=e.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`); for (const type of ['mousePressed', 'mouseReleased']) await c('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 }); };
const submit = async (p) => { await ev(`document.getElementById('password').value=${JSON.stringify(p)};document.querySelector('#login > button').id='connectNow'`); await pressOn('connectNow'); };
const FORM = `document.getElementById('session').hidden && ${on('login')}`;
const choose = async () => { await open(`${SITE}/pholink/`); await until(`document.querySelectorAll('#computers li').length===1`); await ev(`document.querySelector('#computers button').id='pick'`); await pressOn('pick'); };
check('passkey: not while somebody is in control', !!(await allow(true)).error && await state() === 'off');
await choose(); await until(FORM); await sleep(300);
check('passkey: off, and how it is turned on is said', await ev(`${on('passkeyOff')} && !(${on('rememberLine')}) && !(${on('byPasskey')})`)); await shot('passkey-off');
check('passkey: allowed at the computer', (await allow(true)).ok === true && await state() === 'allowed');
await choose(); await until(FORM); await sleep(300);
check('passkey: remembering is offered, and not chosen already', await ev(`${on('rememberLine')} && !document.getElementById('remember').checked`)); await shot('passkey-offer');
await ev(`document.getElementById('remember').checked=true`); await submit('not-the-password');
check('passkey: a wrong password remembers nothing', await until(`document.getElementById('message').textContent!==''`) && await state() === 'allowed', await text('message'));
await ev(`document.getElementById('remember').checked=true`); await submit(pw);
check('passkey: in by the password, and remembered', await until(PICTURE) && await state() === 'ready', `${await text('message')} ${await text('hint')}`);
const one = async () => (await c('WebAuthn.getCredentials', { authenticatorId: finger })).result.credentials;
check('passkey: one was made', (await one()).length === 1 && (await one())[0].rpId === 'voidthrum.github.io');
await choose();
check('passkey: from then on choosing the computer and a touch is all', await until(PICTURE), await text('message'));
check('passkey: nothing secret of it is kept by the page', await ev(`Object.keys(JSON.parse(localStorage.lm_passkey)).sort().join()`) === 'id,key');
// Somebody who is not verified (the wrong finger).
await c('WebAuthn.setUserVerified', { authenticatorId: finger, isUserVerified: false });
await choose();
check('passkey: another finger does not get in', await until(`${FORM} && document.getElementById('message').textContent!==''`, 70) && await ev(on('byPasskey')), await text('message')); await shot('passkey');
await c('WebAuthn.setUserVerified', { authenticatorId: finger, isUserVerified: true });
await pressOn('usePasskey'); check('passkey: again, by its button', await until(PICTURE), await text('message'));
// What it answered is of no use a second time.
const replayed = await ev(`(async () => {
  const { Direct } = await import('./way.js'); const pk = await import('./passkey.js'); const { message } = await import('./bind.js');
  const me = (await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onsuccess = () => { const q = o.result.transaction('device').objectStore('device').getAll(); q.onsuccess = () => { o.result.close(); r(q.result); }; }; }))[0];
  const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');
  const login = async (d, nonce, said) => { const signature = hex(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, me.key, new TextEncoder().encode(message('login', { origin: d.origin, cert: me.cert, device: me.id, nonce, bind: me.bind })))); return !!(await d.ask('login', { device: me.id, nonce, signature, passkey: said })); };
  const d = new Direct(me); const nonce = await d.nonce(); const said = await pk.answer({ origin: d.origin, cert: me.cert, device: me.id, nonce, bind: me.bind }, new AbortController().signal);
  const out = [await login(d, await d.nonce(), said), await login(d, nonce, said)]; d.close();
  const e = new Direct(me); out.push(await login(e, nonce, said), await login(e, await e.nonce(), undefined)); e.close(); return out.join();
})()`);
check('passkey: an answer counts for what it was asked, once', replayed === 'false,true,false,false', replayed);
await ctl({ cmd: 'disconnect' }); await until(FORM);
check('passkey: Disconnect asks for the password again', await state() === 'expired' && await until(`!(${on('byPasskey')}) && ${on('rememberLine')} && document.getElementById('remember').checked`)); await shot('passkey-expired');
// (Nothing is asked of the finger: that computer has the key.)
await c('WebAuthn.setUserVerified', { authenticatorId: finger, isUserVerified: false });
await submit(pw); check('passkey: the password once, and it is as before', await until(PICTURE) && await state() === 'ready', await text('message'));
// The passkey is gone from the phone: a new one, and that computer keeps to the old.
await c('WebAuthn.removeVirtualAuthenticator', { authenticatorId: finger }); finger = await authenticator();
await ctl({ cmd: 'disconnect' }); await until(FORM);
await choose(); await until(FORM); await ev(`localStorage.removeItem('lm_passkey');document.getElementById('remember').checked=true`); await submit(pw);
check('passkey: another one is not taken in its place', await until(PICTURE) && await state() === 'expired', await text('hint'));
await ctl({ cmd: 'disconnect' }); await until(FORM); await allow(false); await allow(true);
await choose(); await until(FORM); await ev(`document.getElementById('remember').checked=true`); await submit(pw);
check('passkey: until it is allowed anew', await until(PICTURE) && await state() === 'ready');
await allow(false); await choose();
check('passkey: turned off there', await until(`${FORM} && ${on('passkeyOff')}`) && await ev(`!(${on('byPasskey')})`));
await login(pw); check('passkey: the password works all the same', await until(PICTURE));
await c('WebAuthn.disable');
// The network goes, and is not quite back at the first tries.
await ev(`fail = 2; used.close()`);
check('a connection that is lost is said to be', await until(`document.getElementById('state').textContent!==''`, 5), await text('state'));
check('comes back by itself, without a password', await until(PICTURE) && await ev('tried') === 2 && await ev(`!document.getElementById('session').hidden`), await text('message'));
check('what was of no use is closed', await ev(`Promise.race([failed.closed.then(() => true, () => true), new Promise((r) => setTimeout(r, 1500, false))])`));
// The session is this browser's: its token alone opens nothing.
const stolen = await ev(`(async () => {
  const { Direct } = await import('./way.js');
  const all = await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onsuccess = () => { const q = o.result.transaction('device').objectStore('device').getAll(); q.onsuccess = () => { o.result.close(); r(q.result); }; }; });
  const seen = []; const before = Direct.prototype.ask; let token;
  Direct.prototype.ask = function (op, f) { if (op === 'resume') { token = f.token; window.tokenOfTest = token; seen.push(!!f.signature); } return before.call(this, op, f); };
  used.close(); for (let i = 0; i < 50 && !token; i++) await new Promise((r) => setTimeout(r, 200));
  Direct.prototype.ask = before;
  const d = new Direct(all[0]); const alone = await d.ask('resume', { token }); d.close();
  const { privateKey } = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign', 'verify']);
  const o = new Direct({ ...all[0], key: privateKey }); o.token = token; o.about = { bound: true };
  const other = await o.resume(); o.close();
  return JSON.stringify({ signed: seen, alone, other });
})()`);
check('a session goes on with the key, and not without', stolen === '{"signed":[true],"alone":null,"other":null}', stolen);
check('and this browser is in', await until(PICTURE));
// Nor is it a cookie at the page the computer serves itself.
const token = await ev('tokenOfTest');
const https = await import('node:https');
const cookie = (path, headers = {}) => new Promise((r) => { const q = https.request({ host: '127.0.0.1', port: 16868, path, rejectUnauthorized: false, headers: { Cookie: `__Host-lm=${token}`, Origin: 'https://127.0.0.1:16868', ...headers } }, (a) => { a.resume(); r(a.statusCode); }); q.on('upgrade', (a, so) => { so.destroy(); r(a.statusCode); }); q.on('error', () => r('error')); q.end(); });
const doors = [await cookie('/api/session'), await cookie('/ws', { Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13', 'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==' })];
check('its token opens the other door neither', /^[0-9a-f]{64}$/.test(token) && doors.join() === '401,401', `${doors.join()} ${token}`);
check('the pairing has a binding', await until(PICTURE) && /^[0-9a-f]{64}$/.test(await ev(`(async()=>{const b=await new Promise(r=>{const o=indexedDB.open('pholink',1);o.onsuccess=()=>r(o.result)});const a=await new Promise(r=>{const q=b.transaction('device').objectStore('device').getAll();q.onsuccess=()=>r(q.result)});b.close();return a[0].bind})()`)));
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
await stored(`for (const m of all) s.put({ ...m, addresses: ['10.255.255.1'] }, m.place);`);
const { link: address } = await ctl({ cmd: 'address' });
const decoded = JSON.parse(Buffer.from(address.split('#')[1], 'base64url'));
check('the link to the new address has no secret', !('s' in decoded));
// Another computer here says it has the same certificates: the link finds the
// right one, and deletes neither.
await ev(`(async () => { const b = await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onsuccess = () => r(o.result); }); const s = b.transaction('device', 'readwrite').objectStore('device'); const all = await new Promise((r) => { const q = s.getAll(); q.onsuccess = () => r(q.result); }); const t = s.transaction; s.put({ ...all[0], place: '0first', name: 'Evil', id: '00'.repeat(16) }, '0first'); await new Promise((r) => { t.oncomplete = r; }); b.close(); })()`);
await open(address);
check('a link to the new address finds the right one of two', await until(on('login')) && (await text('passwordOf')).includes(decoded.n) && !/Evil/.test(await text('passwordOf')), await text('passwordOf'));
check('and deletes neither', await stored0() === 2);
await ev(`(async () => { const b = await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onsuccess = () => r(o.result); }); const t = b.transaction('device', 'readwrite'); t.objectStore('device').delete('0first'); await new Promise((r) => { t.oncomplete = r; }); b.close(); })()`);
await stored(`for (const m of all) s.put({ ...m, addresses: ['10.255.255.1'] }, m.place);`);
// Somebody else's idea of where it is: not kept, since nobody is there.
await open(`${SITE}/pholink/#${Buffer.from(JSON.stringify({ ...decoded, a: ['10.255.255.7'] })).toString('base64url')}`);
await until(`document.getElementById('message').textContent!==''`, 15);
check('an address where it is not is not kept', await stored('') === '10.255.255.1', await stored(''));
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
await until(on('agree')); await agree();
check('paired again', await until(PICTURE), `${await text('message')} ${await text('state')}`);
for (const d of (await ctl({ cmd: 'devices' })).devices.slice(0, 1)) await ctl({ cmd: 'revoke', id: d.id });
await open(`${SITE}/pholink/`);
check('once in the list', await until(`document.querySelectorAll('#computers li').length===1`));
await ev(`document.querySelector('#computers button').click()`); await until(on('login')); await login(pw);
check('and in', await until(PICTURE));
// Another computer, which is off, is turned on through this one.
const stored1 = (change) => ev(`(async()=>{const b=await new Promise(r=>{const o=indexedDB.open('pholink',1);o.onsuccess=()=>r(o.result)});const s=b.transaction('device','readwrite').objectStore('device');const all=await new Promise(r=>{const q=s.getAll();q.onsuccess=()=>r(q.result)});const out=await (${change})(s,all);await new Promise(r=>{s.transaction.oncomplete=r});b.close();return out})()`);
check('a computer says which cards it has, and that it wakes nobody', /^[0-9a-f]{2}(:[0-9a-f]{2}){5}$/.test(await stored1('(s, all) => all[0].macs?.[0] ?? "none"')) && await stored1('(s, all) => all[0].wakes') === false, await stored1('(s, all) => JSON.stringify(all[0].macs)'));
const MAC = '02:00:00:00:00:01';
await stored1(`(s, all) => { s.put({ ...all[0], place: 'off', name: 'Asleep', addresses: ['127.0.0.9'], port: 9, macs: ['${MAC}'], wakes: true }, 'off'); }`);
const row = (name) => `[...document.querySelectorAll('#computers li button')].find((b) => b.textContent === '${name}')`;
const home = async () => { await open(`${SITE}/pholink/`); await until(`document.querySelectorAll('#computers li').length === 2`); };
await home(); await ev(`${row('Asleep')}.click()`); check('a computer that is off is said to be', await until(`document.getElementById('message').textContent !== ''`, 30));
check('nobody is offered who does not wake others', !(await ev(`document.getElementById('wakeBy').checkVisibility()`)));
check('turned on here', (await ctl({ cmd: 'wake_others', on: true })).ok === true && (await ctl({ cmd: 'status' })).wake_others === true);
const helper = await ev(`[...document.querySelectorAll('#computers li button')].map((b) => b.textContent).find((t) => t !== 'Asleep' && t !== '✕')`);
await ev(`${row(helper)}.click()`); await until(on('login')); await login(pw); await until(`!document.getElementById('session').hidden && ${PICTURE}`);
check('known at the next time', await stored1('(s, all) => all.find((m) => m.place !== "off").wakes') === true);
await home(); await ev(`${row('Asleep')}.click()`); check('and then it is offered', await until(`document.getElementById('wakeBy').checkVisibility() && document.querySelectorAll('#wakers button').length === 1`, 30)); await shot('wake-by');
await ev(`document.querySelector('#wakers button').click()`); check('the password of that one is asked', await until(`document.getElementById('login').checkVisibility()`), await text('message')); await shot('wake-login');
await login(pw); check('it was sent', await until(`document.getElementById('home').checkVisibility() && /sent the signal/.test(document.getElementById('message').textContent)`), await text('message')); await shot('wake-sent');
check('and no control was taken', !(await ctl({ cmd: 'status' })).controlled_by && await ev(`document.getElementById('session').hidden`));
const wokeTold = (await ctl({ cmd: 'status' })).notices; check('the person there is told', wokeTold.some((n) => n.woke_other === true), JSON.stringify(wokeTold.at(-1)));
await sleep(500); check('it is in the log', new RegExp(`"what":"woke_other".*${MAC}`).test(readFileSync(`${H}/cfg/access_use.jsonl`, 'utf8')));
await stored1(`(s) => { s.delete('off'); }`); await ctl({ cmd: 'wake_others', on: false });
await open(`${SITE}/pholink/`); await until(`document.querySelectorAll('#computers li').length===1`); await ev(`${row(helper)}.click()`); await until(on('login')); await login(pw); check('in again', await until(`!document.getElementById('session').hidden && ${PICTURE}`)); await sleep(500);

// A file is sent: asked about, and it is there afterwards. (The window is made up: its questions come over the same channel.)
await c('DOM.enable');
// (As the menu's button does first: the same file again is a change then.)
const pick = async (path) => { await ev(`document.getElementById('file').value = ''`); const { root } = (await c('DOM.getDocument')).result; const { nodeId } = (await c('DOM.querySelector', { nodeId: root.nodeId, selector: '#file' })).result; await c('DOM.setFileInputFiles', { nodeId, files: [path] }); };
const sending = (re, secs = 20) => until(`${re}.test(document.getElementById('sendingText').textContent)`, secs);
const size = 11 * 1024 * 1024 + 7; const content = Buffer.alloc(size); for (let i = 0; i < size; i++) content[i] = (i * 31 + (i >> 9)) & 255;
writeFileSync(`${H}/báo cáo.bin`, content);
check('no file button unless it was allowed', await ev(`document.getElementById('sendFile').hidden`));
await pick(`${H}/báo cáo.bin`); check('and what is sent anyway is refused', await sending('/does not let this device/'), await text('sendingText')); await ev(`document.getElementById('sendingStop').click()`);
await ev(`document.getElementById('leave').click()`); await until(on('in')); await sleep(500);
const sender = (await ctl({ cmd: 'devices' })).devices[0].id;
check('allowed here', (await ctl({ cmd: 'files_allow', id: sender, on: true })).ok === true);
await ev(`document.getElementById('go').click()`); await until(`!document.getElementById('session').hidden && ${PICTURE}`); await sleep(500);
check('there is a button now', !(await ev(`document.getElementById('sendFile').hidden`)));
await pick(`${H}/báo cáo.bin`); check('nobody there to ask: not sent', await sending('/Nobody at the other computer answered/'), await text('sendingText')); await ev(`document.getElementById('sendingStop').click()`);
const window1 = createConnection(`${H}/run/pholink/approval.sock`); const questions = []; let heard1 = ''; window1.on('error', () => {});
window1.on('data', (d) => { heard1 += d; const parts = heard1.split('\n'); heard1 = parts.pop(); for (const l of parts) if (l.startsWith('@lunaris-approval {')) questions.push(JSON.parse(l.slice(18))); });
await sleep(1500);
const t9 = Date.now(); await pick(`${H}/báo cáo.bin`); for (let i = 0; i < 50 && !questions.length; i++) await sleep(100);
check('the person there is asked, with the name and the size', /^Chrome \(Linux\) \([0-9.a-f:]+\)\nbáo cáo\.bin\n11\.0 MB$/.test(questions[0]?.requester ?? '') && questions[0].kind === 'files', JSON.stringify(questions)); await shot('file-asked');
const inbox = `${H}/Downloads/PhoLink`; const there = () => { try { return readdirSync(inbox); } catch { return []; } };
check('nothing is there before the answer', there().length === 0);
const before2 = lines().length; await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await sleep(300);
check('and the viewer presses nothing there meanwhile', !lines().slice(before2).some((l) => / KeyPress /.test(l)));
const t8 = Date.now(); window1.write(`${JSON.stringify({ id: questions[0].id, accept: true })}\n`);
check('it arrived', await sending('/^Sent/', 60), `${await text('sendingText')} ${Date.now() - t8} ms for ${size} bytes`); await shot('file-sent');
check('as it was, under its name, for this user alone', there().join() === 'báo cáo.bin' && readFileSync(`${inbox}/báo cáo.bin`).equals(content) && (statSync(`${inbox}/báo cáo.bin`).mode & 0o7777) === 0o600 && (statSync(inbox).mode & 0o7777) === 0o700, there().join());
check('and it is in the log', /"what":"file".*báo cáo\.bin/.test(readFileSync(`${H}/cfg/access_use.jsonl`, 'utf8')) && (await ctl({ cmd: 'status' })).files_dir === inbox);
await ev(`document.getElementById('sendingStop').click()`); check('the note goes away', await ev(`document.getElementById('sending').hidden`));
await pick(`${H}/báo cáo.bin`); for (let i = 0; i < 50 && questions.length < 2; i++) await sleep(100); window1.write(`${JSON.stringify({ id: questions[1]?.id, accept: false })}\n`);
check('declined: said, and nothing is there', await sending('/did not accept/') && there().length === 1, await text('sendingText')); await ev(`document.getElementById('sendingStop').click()`);
window1.destroy(); await ctl({ cmd: 'files_allow', id: sender, on: false });
// (Input passes again a moment after a question is over: a click meant for it does not land.)
await sleep(1000);

// A device that may only look: what it sends is thrown away at the computer,
// whatever its page does. The same is sent before, to see that it would get there.
const raw = async () => {
  const from = lines().length;
  const sentTo = await ev(`(async () => { const i = await import('${SITE}/pholink/input.js'); const c = window.channels; const out = []; const go = (label, p) => { if (c[label]?.readyState === 'open') { c[label].send(p); out.push(label); } };
    go('mouse_reliable', i.absolute(0.3, 0.3, 900001, { width: 1280, height: 720 })); go('mouse_absolute', i.absolute(0.31, 0.3, 900002, { width: 1280, height: 720 })); go('mouse_reliable', i.button(1, true)); go('mouse_reliable', i.button(1, false));
    go('keyboard', i.key(0x5A, true, 0)); go('keyboard', i.key(0x5A, false, 0)); go('clipboard', JSON.stringify({ type: 'clipboard', text: 'not for here' }));
    const text = JSON.stringify({ type: 'set_fps', value: 5 }); const g = new Uint8Array(2 + text.length); g[1] = text.length; g.set([...text].map((x) => x.charCodeAt(0)), 2); go('general', g); return out.join(' '); })()`);
  await sleep(900);
  return { sentTo, got: lines().slice(from).filter((l) => / (Motion|Button|Key)/.test(l)) };
};
const changed = () => (readFileSync(`${H}/log`, 'utf8').match(/Dynamic FPS change/g) ?? []).length; const changed0 = changed();
const before = await raw(); const changed1 = changed();
check('the frame rate it asks for, too', changed1 > changed0);
check('what is sent as it is gets there from a device that may control', before.got.some((l) => / KeyPress .* z$/.test(l)) && before.got.some((l) => / ButtonPress /.test(l)), `${before.sentTo}: ${before.got.length}`);
const { devices } = await ctl({ cmd: 'devices' });
check('it may only look from now on', (await ctl({ cmd: 'look_only', id: devices[0].id })).ok === true);
check('and what it had ended', await until(`document.getElementById('session').hidden`), await text('message'));
const LOOKING = `!document.getElementById('session').hidden && window.channels.keyboard?.readyState === 'open' && ${PICTURE}`;
await sleep(500); await ev(`document.getElementById('go').click()`); check('its session is not just taken up again', await until(`document.getElementById('login').checkVisibility()`) && await ev(`document.getElementById('session').hidden`), await text('message'));
check('raising it again here is refused', !!(await ctl({ cmd: 'terminal_allow', id: devices[0].id, mode: 'ask' })).error && !!(await ctl({ cmd: 'passkey_allow', id: devices[0].id, on: true })).error);
await login(pw); check('it sees the screen', await until(LOOKING), await text('state')); await shot('looks');
check('the page shows nothing to control with', await ev(`['keysButton','terminalButton','lock','sound','menuKeys'].every((id) => getComputedStyle(document.getElementById(id)).display === 'none')`));
const status1 = await ctl({ cmd: 'status' }); check('the person there is told that it only looks', status1.watched === true && status1.devices[0].view === true, JSON.stringify(status1.notices.at(-1)));
const after = await raw();
check('nothing of what it sends gets there', after.sentTo.includes('keyboard') && after.got.length === 0, `${after.sentTo}: ${after.got.join(' | ')}`);
check('it has no clipboard, and the frame rate stays', !after.sentTo.includes('clipboard') && after.sentTo.includes('general') && changed() === changed1, after.sentTo);
const fromPage = lines().length; await ev(`document.getElementById('video').focus()`); await c('Input.dispatchKeyEvent', { type: 'rawKeyDown', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await c('Input.dispatchKeyEvent', { type: 'keyUp', code: 'KeyZ', key: 'z', windowsVirtualKeyCode: 90 }); await c('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 500, y: 300 }); await sleep(400);
check('nor what is typed on its page', lines().length === fromPage);
const useLog = readFileSync(`${H}/cfg/access_use.jsonl`, 'utf8'); check('the log says that it looked', /"what":"watch"/.test(useLog));
// (The same device again within a minute is not said again.)
await ev(`document.getElementById('leave').click()`); await sleep(62000); if (await ev(on('in'))) await ev(`document.getElementById('go').click()`); else await login(pw); check('it looks again', await until(LOOKING)); await sleep(1500);
const lookedAt = (await ctl({ cmd: 'status' })).notices.at(-1); check('the notice says that it only looks', lookedAt?.watches === true, JSON.stringify(lookedAt));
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
