import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { agreed, local, message, oldNumber, ownHashes, owners } from '../../src/web/page/bind.js';

const sha = (text) => createHash('sha256').update(text).digest('hex');
const CERT = 'ab'.repeat(32);
/** The computer's side (access.rs), with its own idea of the certificates. */
const computer = (publicKey, secret, certs, cert = CERT) => {
  const ours = randomBytes(32).toString('hex');
  const request = randomBytes(16).toString('hex');
  const all = (theirs) => `${publicKey}\n${secret}\n${cert}\n${certs.join(',')}\n${theirs}\n${ours}`;
  const out = { request, cert, commitment: sha(`pholink commit v1\n${request}\n${ours}`), ours, told: null };
  out.tell = async (theirs) => { out.told = theirs; return ours; };
  out.number = () => String(parseInt(sha(`pholink pair v2\n${all(out.told)}`).slice(0, 8), 16) % 1000000).padStart(6, '0');
  out.bind = () => sha(`pholink bind v1\n${all(out.told)}`);
  return out;
};

test('both sides work out the same', async () => {
  const c = computer('04aa', 'cd', ['x', 'y']);
  const both = await agreed({ publicKey: '04aa', secret: 'cd', certs: ['x', 'y'] }, c, c.tell);
  assert.deepEqual(both, { number: c.number(), bind: c.bind() });
  assert.match(c.told, /^[0-9a-f]{64}$/);
});

test('whoever is in between is seen', async () => {
  for (const [key, certs, cert] of [['04bb', ['x'], CERT], ['04aa', ['evil'], CERT], ['04aa', ['x', 'evil'], CERT], ['04aa', ['x'], 'cd'.repeat(32)]]) {
    const c = computer(key, 'cd', certs, cert);
    const both = await agreed({ publicKey: '04aa', secret: 'cd', certs: ['x'] }, { request: c.request, cert: CERT, commitment: c.commitment, publicKey: key, certs }, c.tell);
    assert.notEqual(both.bind, c.bind());
  }
  // Another number than the one it committed to, or none.
  const c = computer('04aa', 'cd', ['x']);
  for (const answer of ['00'.repeat(32), undefined, '', 7, `${c.ours}\n`]) assert.equal(await agreed({ publicKey: '04aa', secret: 'cd', certs: ['x'] }, c, async () => answer), null);
  let asked = false;
  for (const bad of [{ commitment: undefined }, { commitment: 'x' }, { cert: undefined }, { cert: `${CERT}\nmore` }]) assert.equal(await agreed({ publicKey: '04aa', secret: 'cd', certs: ['x'] }, { ...c, ...bad }, async () => { asked = true; return c.ours; }), null);
  assert.equal(asked, false, 'nothing is told before it is committed');
});

test('what is signed is for one pairing', () => {
  const of = { origin: 'o', cert: 'c', device: 'd', nonce: 'n' };
  assert.equal(message('login', of), 'pholink login v1\no\nc\nd\nn');
  assert.equal(message('login', { ...of, bind: '' }), message('login', of));
  assert.equal(message('resume', { ...of, bind: 'b', more: ['t'] }), 'pholink resume v2\no\nc\nd\nn\nt\nb');
  assert.notEqual(message('passkey', { ...of, bind: 'a' }), message('passkey', { ...of, bind: 'b' }));
});

test('the old number is the one of before', async () => {
  assert.equal(await oldNumber('04', 'x'), String(parseInt(sha('pholink pair v1\n04\nx').slice(0, 8), 16) % 1000000).padStart(6, '0'));
});

test('a link leads to a LAN or VPN', () => {
  for (const a of ['10.0.0.1', '172.16.0.1', '172.31.255.1', '192.168.1.2', '100.64.0.1', '100.127.0.9', '169.254.1.1', '127.0.0.1', '::ffff:192.168.1.1', '::1', 'fd00::1', 'fc12:3::4', 'fe80::1', 'FEBF::1']) assert.ok(local(a), a);
  for (const a of ['203.0.113.9', '8.8.8.8', '010.8.8.8', '100.064.1.1', '172.016.1.1', '0x0a.0.0.1', '10.0.0.01', '172.15.0.1', '172.32.0.1', '192.169.0.1', '100.63.0.1', '100.128.0.1', '::ffff:8.8.8.8', '2001:db8::1', 'fec0::1', 'ff02::1', '::', '10.0.0.256', '10.0.0', '167772161', '10.1', '', 'fc::1', '64:ff9b::a00:1']) assert.ok(!local(a), a);
});

test('a computer does not become another', () => {
  const all = [{ name: 'A', hashes: ['1', '2'] }, { name: 'B', hashes: ['3'] }];
  assert.deepEqual(ownHashes(['3', '4', '1'], all), ['4']);
  assert.deepEqual(owners(all, ['1', '2']).map((m) => m.name), ['A']);
  assert.deepEqual(owners(all, ['1', '3']), []);
});
