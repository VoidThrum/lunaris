// What both sides of a pairing work out for themselves, and what is signed
// afterwards (agent web/access.rs). No DOM here: tested with node.
export const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('');
const sha256 = (text) => crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
const digits = async (text) => String(new DataView(await sha256(text)).getUint32(0) % 1000000).padStart(6, '0');

/** As a computer before 0.9.6, or one that serves its own page, shows them. */
export const oldNumber = (publicKey, code) => digits(`pholink pair v1\n${publicKey}\n${code}`);

const HEX32 = /^[0-9a-f]{64}$/;

/** Pairs by a link: what the person compares, and the pairing's binding.
 *  `tell(theirs)` says this browser's number only once the computer is
 *  committed to its own: whoever is in between gets one guess. Null when what
 *  it says then is not what it committed to. */
export const agreed = async ({ publicKey, secret, certs }, said, tell) => {
  // (Of what it says, these and nothing more: the rest is not its to choose.)
  const { request, cert, commitment } = said;
  if (typeof request !== 'string') return null;
  if (!HEX32.test(cert) || !HEX32.test(commitment)) return null;
  const theirs = hex(crypto.getRandomValues(new Uint8Array(32)));
  const ours = await tell(theirs);
  if (typeof ours !== 'string' || !HEX32.test(ours)) return null;
  if (hex(await sha256(`pholink commit v1\n${request}\n${ours}`)) !== commitment) return null;
  const all = `${publicKey}\n${secret}\n${cert}\n${certs.join(',')}\n${theirs}\n${ours}`;
  return { number: await digits(`pholink pair v2\n${all}`), bind: hex(await sha256(`pholink bind v1\n${all}`)) };
};

/** What is signed to `what` (login, resume, logout, passkey). With the
 *  pairing's binding it is of use at one computer only, whatever another says
 *  its certificate, this device's id and the nonce are. */
export const message = (what, { origin, cert, device, nonce, bind, more = [] }) => {
  const parts = [origin, cert, device, nonce, ...more];
  return bind ? `pholink ${what} v2\n${parts.join('\n')}\n${bind}` : `pholink ${what} v1\n${parts.join('\n')}`;
};

/** A LAN or VPN address, as the agent takes them (net.rs): a link leads
 *  nowhere else. (No zeros in front: browsers read such numbers as octal.) */
export const local = (address) => {
  const v4 = /^(?:::ffff:)?(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})$/i.exec(address);
  if (v4) {
    const [a, b, c, d] = v4.slice(1).map(Number);
    if ([a, b, c, d].some((n) => n > 255)) return false;
    return a === 10 || a === 127 || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168) || (a === 169 && b === 254) || (a === 100 && b >= 64 && b < 128);
  }
  return address === '::1' || /^f[cd][0-9a-f]{2}:/i.test(address) || /^fe[89ab][0-9a-f]:/i.test(address);
};

/** The computers a link with these certificates can be of. */
export const owners = (all, hashes) => all.filter((m) => hashes.every((h) => m.hashes.includes(h)));

/** `found`, without the certificates another computer here has: what it says
 *  of itself must not make it that one. */
export const ownHashes = (found, all) => found.filter((h) => !all.some((m) => m.hashes.includes(h)));
