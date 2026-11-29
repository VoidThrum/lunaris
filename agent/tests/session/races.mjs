// What the person does while the page waits for the network: the page as it
// is on GitHub in a real browser, with computers that are only made up.
// node races.mjs <CDP port> <page folder>
import { readFileSync } from 'node:fs';
const [,, cdp, page] = process.argv;
const SITE = 'https://voidthrum.github.io';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ws = new WebSocket((await (await fetch(`http://127.0.0.1:${cdp}/json/version`)).json()).webSocketDebuggerUrl);
await new Promise((r) => { ws.onopen = r; });
let n = 0; const wait = {}; let s;
const c = (method, params = {}, sessionId = s) => new Promise((r) => { wait[++n] = r; ws.send(JSON.stringify({ id: n, method, params, sessionId })); });
const TYPES = { html: 'text/html; charset=utf-8', js: 'text/javascript; charset=utf-8', css: 'text/css; charset=utf-8' };
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id) wait[d.id]?.(d);
  else if (d.method === 'Fetch.requestPaused') {
    const name = new URL(d.params.request.url).pathname.replace('/pholink/', '') || 'index.html';
    c('Fetch.fulfillRequest', { requestId: d.params.requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: TYPES[name.split('.').pop()] }], body: readFileSync(`${page}/${name}`).toString('base64') });
  }
};
const { targetInfos } = (await c('Target.getTargets')).result;
s = (await c('Target.attachToTarget', { targetId: targetInfos.find((t) => t.type === 'page').targetId, flatten: true })).result.sessionId;
await c('Page.enable');
await c('Fetch.enable', { patterns: [{ urlPattern: `${SITE}/*` }] });
// Computers: what each was sent, whether it answers yet, whom it knows.
await c('Page.addScriptToEvaluateOnNewDocument', { source: `
  window.sent = {}; window.slow = new Set(); window.mute = new Set(); window.refuse = new Set();
  window.WebTransport = class {
    constructor(url) {
      const host = new URL(url).hostname; const self = this; let out;
      this.closed = new Promise(() => {});
      this.ready = (async () => { while (slow.has(host)) await new Promise((r) => setTimeout(r, 50)); if (refuse.has(host)) throw new Error('no'); })();
      this.close = () => { try { out?.close(); } catch {} };
      this.createBidirectionalStream = async () => ({
        readable: new ReadableStream({ start: (x) => { out = x; } }),
        writable: new WritableStream({ write: async (bytes) => {
          const m = JSON.parse(new TextDecoder().decode(bytes)); (sent[host] ??= []).push(m);
          while (mute.has(m.op)) await new Promise((r) => setTimeout(r, 50));
          const answer = { pair: { request: 'ab' }, status: { state: 'waiting' }, known: { known: true }, nonce: { nonce: '00' }, login: { error: 'denied' } }[m.op] ?? {};
          out.enqueue(new TextEncoder().encode(JSON.stringify({ id: m.id, ...answer }) + '\\n'));
        } }),
      });
    }
  };` });
const ev = async (expression) => { const r = (await c('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })).result; return r.exceptionDetails ? `! ${JSON.stringify(r.exceptionDetails).slice(0, 300)}` : r.result?.value; };
const until = async (e, secs = 5) => { for (let i = 0; i < secs * 10; i++) { if (await ev(e) === true) return true; await sleep(100); } return false; };
const on = (id) => `!!document.getElementById('${id}') && !document.getElementById('${id}').hidden`;
const click = (what) => ev(`document.querySelector(${JSON.stringify(what)}).click()`);
const sent = async (host) => JSON.stringify(await ev(`sent[${JSON.stringify(host)}] ?? []`));
let bad = 0;
const check = (what, ok, more = '') => { if (!ok) bad++; console.log(ok ? 'ok  ' : 'FAIL', what, more); };
const A = '10.0.0.1'; const B = '10.0.0.2';
const SECRET = 'cd'.repeat(16);
const link = `#${Buffer.from(JSON.stringify({ n: 'A', p: 6868, a: [A], h: ['ab'.repeat(32)], s: SECRET })).toString('base64url')}`;
const fresh = async (hash = '') => { await c('Page.navigate', { url: 'about:blank' }); await c('Page.navigate', { url: `${SITE}/pholink/${hash}` }); await until(`document.readyState==='complete' && ['home','wait','login','check'].some((i) => !document.getElementById(i).hidden)`); };
const remember = () => ev(`(async () => {
  const base = await new Promise((r) => { const o = indexedDB.open('pholink', 1); o.onupgradeneeded = () => o.result.createObjectStore('device'); o.onsuccess = () => r(o.result); });
  for (const [name, ip, h] of [['A', '${A}', 'ab'], ['B', '${B}', 'cd']]) {
    const { privateKey } = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, ['sign', 'verify']);
    const t = base.transaction('device', 'readwrite'); t.objectStore('device').put({ place: name, id: name, cert: h, key: privateKey, name, addresses: [ip], port: 6868, hashes: [h.repeat(32)] }, name);
    await new Promise((r) => { t.oncomplete = r; });
  } base.close(); })()`);

await c('Storage.clearDataForOrigin', { origin: SITE, storageTypes: 'all' });
await fresh(); await remember();

// A link's secret, with another computer chosen while the link's is reached.
await fresh();
await ev(`slow.add('${A}')`);
await ev(`location.hash = ${JSON.stringify(link)}`); await until(on('wait'));
await click('#back'); await until(on('home'));
await click('#computers li:nth-child(2) button'); await until(on('login'));
await ev(`slow.delete('${A}')`); await sleep(800);
check('the secret of a link goes to no other computer', !(await sent(B)).includes(SECRET), await sent(B));
check('and what was chosen stays', await ev(on('login')) && (await ev(`document.getElementById('passwordOf').textContent`)).includes('B'));

// A password, with another computer chosen while it is being sent.
await fresh();
await click('#computers li:nth-child(1) button'); await until(on('login'));
await ev(`mute.add('nonce')`);
await ev(`document.getElementById('password').value='the password of A';document.getElementById('login').requestSubmit()`); await sleep(300);
await click('#back'); await until(on('home'));
await click('#computers li:nth-child(2) button'); await until(on('login'));
await ev(`mute.clear()`); await sleep(800);
check('a password goes to no other computer', !(await sent(B)).includes('the password of A'), await sent(B));
check('nor is anything signed for another', !(await sent(B)).includes('"login"'));
check('what was typed for one is not left for the other', await ev(`document.getElementById('password').value`) === '');

// Two computers chosen one after the other: the second counts.
await fresh();
await ev(`slow.add('${A}')`);
await click('#computers li:nth-child(1) button'); await until(on('wait'));
await click('#back'); await until(on('home'));
await ev(`slow.delete('${A}')`); await sleep(800);
check('gone back, nothing comes up by itself', await ev(on('home')));

// What a browser that cannot open links says.
await ev(`refuse.add('${A}')`);
await click('#computers li:nth-child(1) button');
check('a computer that is not there is said to be', await until(`document.getElementById('message').textContent!==''`));
await c('Emulation.setUserAgentOverride', { userAgent: 'Mozilla/5.0 (X11; Linux x86_64; rv:158.0) Gecko/20100101 Firefox/158.0' });
await fresh(); await ev(`refuse.add('${A}')`);
await click('#computers li:nth-child(1) button'); await until(`document.getElementById('message').textContent!==''`);
check('Firefox is told the way that works there', /Other ways|Cách khác/.test(await ev(`document.getElementById('message').textContent`)), await ev(`document.getElementById('message').textContent`));
await c('Page.addScriptToEvaluateOnNewDocument', { source: 'delete window.WebTransport;' });
await c('Page.navigate', { url: 'about:blank' }); await c('Page.navigate', { url: `${SITE}/pholink/${link}` }); await sleep(800);
check('a link that cannot be opened does not stay in the address bar', await ev('location.hash') === '');
console.log(bad ? `${bad} FAILED` : 'all ok');
process.exit(bad ? 1 : 0);
