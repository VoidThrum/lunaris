// The steps of the guide, with a picture of each; see run.sh.
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { createConnection } from 'node:net';
import { execSync } from 'node:child_process';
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

const win = async (n) => { await sleep(1800); execSync(`ffmpeg -loglevel error -y -f x11grab -video_size 480x${WIN} -i :97 -frames:v 1 ${H}/${n}.png`); };
const click = (...at) => execSync(`python3 -I ${process.env.D}/click.py ${at.join(' ')}`);
const WIN = 640;
const phone = async () => { await c('Emulation.setDeviceMetricsOverride', { width: 412, height: 780, deviceScaleFactor: 2, mobile: true }); await c('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 }); };
await c('Storage.clearDataForOrigin', { origin: SITE, storageTypes: 'all' });
await c('Emulation.setUserAgentOverride', { userAgent: (await ev('navigator.userAgent')).replace(/\([^)]*\)/, '(Linux; Android 10; K)'), acceptLanguage: 'en-US' });
await phone(); await open(`${SITE}/pholink/`); await until(on('empty')); 
click(); await win('w-ready'); click('240,172,1'); await win('w-link'); click('60,399,0'); const { link } = await ctl({ cmd: 'invite' }); await open(link);
check('number', await until(on('check'))); await sleep(400);
await shot('phone-check'); await win('w-allow');
const { pending } = await ctl({ cmd: 'pending' }); await ctl({ cmd: 'answer', check: pending.check, accept: true });
await until(on('agree')); await sleep(300); await ev(`document.getElementById('agree').click()`);
check('in', await until(PICTURE)); check('not over the picture', await ev(`(()=>{const r=document.elementFromPoint(206,390);return !!r.closest('#session')})()`)); await sleep(3000); await win('w-banner'); click('428,44,1'); await sleep(5000); await shot('phone'); await win('w-control');
await ev(`document.getElementById('more').click()`); await sleep(500); await shot('phone-sheet');
await ev(`document.getElementById('sheet').hidden=true`);
await ev(`document.getElementById('phoneChat').click()`); await ev(`(()=>{const x=document.getElementById('chatText');x.value='Hi, can you see my pointer?';document.getElementById('chatForm').requestSubmit()})()`);
await sleep(400); await ctl({ cmd: 'chat', text: 'Yes, go ahead.', to: (await ctl({ cmd: 'status' })).chat_with }); await sleep(500);
await ev(`document.getElementById('chatNote').textContent=''`); await ev(`document.activeElement.blur()`); await shot('phone-chat');
await ctl({ cmd: 'disconnect' }); await until(on('login'));
await open(`${SITE}/pholink/`); await until(`document.querySelectorAll('#computers li').length===1`); await sleep(300); await shot('phone-home');
await ev(`document.querySelector('#computers button').click()`); await until(on('login')); await sleep(400); await shot('phone-login');
await ev(`document.getElementById('password').value=${JSON.stringify(pw)};document.getElementById('login').requestSubmit()`);
check('again', await until(PICTURE));
await ctl({ cmd: 'disconnect' }); await until(`document.getElementById('session').hidden && ${on('login')}`);
const { id } = (await ctl({ cmd: 'devices' })).devices[0];
await ctl({ cmd: 'terminal_allow', id, mode: 'always' }); await ctl({ cmd: 'passkey_allow', id, on: true });
await open(`${SITE}/pholink/`); await until(`document.querySelectorAll('#computers li').length===1`);
await ev(`document.querySelector('#computers button').click()`); await until(on('rememberLine')); await sleep(400); await shot('phone-remember');
await ev(`document.getElementById('password').value=${JSON.stringify(pw)};document.getElementById('login').requestSubmit()`);
check('with a terminal', await until(PICTURE)); await ev(`document.getElementById('phoneTerminal').click()`);
check('the terminal', await until(`document.getElementById('termState').textContent!==''`)); await sleep(1200);
for (const line of ['clear', 'uname -s', 'for n in 1 2 3; do echo "line $n"; done']) {
  await c('Input.insertText', { text: line }); for (const type of ['keyDown', 'keyUp']) await c('Input.dispatchKeyEvent', { type, code: 'Enter', key: 'Enter', windowsVirtualKeyCode: 13, ...(type === 'keyDown' && { text: '\r' }) }); await sleep(400);
}
await sleep(600); await shot('phone-terminal'); click('428,44,1'); await win('w-terminal');
await ev(`document.getElementById('termHide').click()`); await ev(`document.getElementById('phoneLeave').click()`); await until(on('in')); await ev(`document.getElementById('go').click()`); check('once more', await until(PICTURE)); await sleep(500);
const night = spawn('python3', ['-I', `${process.env.D}/../../../agent/tests/session/blank.py`], { env: { PATH: process.env.PATH, DISPLAY: ':99' }, stdio: 'ignore' });
check('dark', await until(on('offer'), 15)); await sleep(300); await shot('phone-dark'); await ev(`document.getElementById('more').click()`); await ev(`document.getElementById('sheetSend').click()`); await sleep(400); await shot('phone-keys'); night.kill();
await ctl({cmd:'disconnect'}); process.exit(bad);
