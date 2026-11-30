// node --test agent/tests/page/
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { ENGLISH, speak, t } from '../../src/web/page/text.js';

const page = (name) => readFileSync(new URL(`../../src/web/page/${name}`, import.meta.url), 'utf8');

test('everything the page says is in both languages', () => {
  const said = new Set();
  for (const name of ['app.js', 'viewer.js', 'phone.js', 'chat.js', 'terminal.js', 'passkey.js', 'keysmenu.js']) for (const m of page(name).matchAll(/\bt\('([^']+)'/g)) said.add(m[1]);
  for (const m of page('index.html').matchAll(/data-t(?: hidden)?>([^<]+)</g)) said.add(m[1]);
  for (const m of page('index.html').matchAll(/data-label="([^"]+)"/g)) said.add(m[1]);
  assert.ok(said.size > 40);
  assert.deepEqual([...said].filter((s) => !ENGLISH[s]), []);
  // (Nothing shown without it.)
  assert.deepEqual(page('viewer.js').match(/(?:status|end)\('[^']+'\)/g), null);
});

// What the page says of itself ("no account, no tracker, nothing of it saved")
// stays so: nothing is loaded from elsewhere, and no password is put away.
test('the page does what it says of itself', () => {
  const html = page('index.html');
  assert.match(html, /default-src 'none'; script-src 'self'; style-src 'self';/);
  assert.deepEqual([...html.matchAll(/(?:src|href)="(https?:[^"]+)"/g)].map((m) => m[1]).filter((u) => !u.startsWith('https://github.com/VoidThrum/pholink') && u !== 'https://github.com/collyn/lunaris'), []);
  for (const name of ['app.js', 'viewer.js', 'phone.js', 'chat.js', 'way.js', 'input.js', 'touch.js', 'terminal.js', 'shell.js', 'passkey.js', 'bind.js', 'guard.js', 'keysmenu.js', 'sendkeys.js', 'wake.js']) {
    assert.doesNotMatch(page(name), /sendBeacon|XMLHttpRequest|getUserMedia|geolocation|document\.cookie|iceServers|(?:setItem|\.put)\([^)]*assword/, name);
    assert.doesNotMatch(page(name), /fetch\(['"`]https?:/, name);
  }
});

test('the language is the browser\'s, with what is filled in', () => {
  speak('vi-VN');
  assert.equal(t('Mật khẩu của {0}', 'pc'), 'Mật khẩu của pc');
  speak('en-US');
  assert.equal(t('Mật khẩu của {0}', 'pc'), 'Password of pc');
});
