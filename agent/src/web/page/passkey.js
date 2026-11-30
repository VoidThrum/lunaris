// Passkeys: the finger, the face or the screen lock in place of a computer's
// password, for a while. One for all computers; each allows it for itself, and
// asks for this browser's own key besides. What is kept here is public.
const NAME = 'lm_passkey';
const TIME = 50000; // (The computer's nonce lasts a minute.)

export const url64 = (buffer) => btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
export const bytes = (text) => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));

/** The point of a P-256 key as browsers give it (SPKI), in hex; else null. */
export const point = (spki) => {
  const all = [...new Uint8Array(spki)].map((b) => b.toString(16).padStart(2, '0')).join('');
  return /^3059301306072a8648ce3d020106082a8648ce3d030107034200(04[0-9a-f]{128})$/.exec(all)?.[1] ?? null;
};

/** What was kept, if that is what it is. */
export const read = (text) => {
  try {
    const { id, key } = JSON.parse(text);
    return /^[\w-]{1,1400}$/.test(id) && /^04[0-9a-f]{128}$/.test(key) ? { id, key } : null;
  } catch { return null; }
};

export const kept = () => { try { return read(localStorage.getItem(NAME)); } catch { return null; } };
export const offered = () => 'PublicKeyCredential' in window && !!navigator.credentials;

/** The person touches; null when they do not, or there is no such passkey. */
const touched = async (work) => { try { return await work(); } catch (e) { console.warn(e.name); return null; } };

const get = (challenge, { id }, signal) => touched(() => navigator.credentials.get({
  signal,
  publicKey: { challenge, rpId: location.hostname, allowCredentials: [{ type: 'public-key', id: bytes(id) }], userVerification: 'required', timeout: TIME },
}));

const random = () => crypto.getRandomValues(new Uint8Array(32));

const create = async (signal) => {
  const made = await touched(() => navigator.credentials.create({
    signal,
    publicKey: {
      challenge: random(),
      rp: { id: location.hostname, name: 'PhoLink' },
      user: { id: random(), name: 'PhoLink', displayName: 'PhoLink' },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
      authenticatorSelection: { residentKey: 'preferred', userVerification: 'required' },
      attestation: 'none',
      timeout: TIME,
    },
  }));
  const spki = made?.response.getPublicKey?.();
  const key = spki && point(spki);
  if (!key) return null;
  return { id: url64(made.rawId), key };
};

/** There is one, and the person did not touch: a new one is made only when
 *  they say so (other computers know the one there is). */
export const ASK = 'ask';
/** Made, and taken by no computer yet: {who, passkey}. */
let made = null;

/** The passkey to remember this browser by at the computer `who`, ASK, or
 *  null. `known`: that computer has it already, so only the password was
 *  missing. `fresh`: the person wants a new one. Otherwise one touch: that the
 *  one kept here is still there. */
export const toRemember = async ({ known, who, fresh }, signal) => {
  const old = kept();
  if (old && known) return old;
  if (made?.who === who) return made.passkey;
  if (old && !fresh) {
    if (await get(random(), old, signal)) return old;
    return signal.aborted ? null : ASK;
  }
  if (signal.aborted) return null;
  const passkey = await create(signal);
  made = passkey && { who, passkey };
  return passkey;
};

/** A computer took it, and with a right password: only now it is the one. */
export const remembered = (passkey) => {
  try { localStorage.setItem(NAME, JSON.stringify(passkey)); } catch { /* private window */ }
  made = null;
};

/** Its answer, for this computer, this device and this once. */
export const answer = async ({ origin, cert, device, nonce }, signal) => {
  const passkey = kept();
  if (!passkey) return null;
  const text = new TextEncoder().encode(`pholink passkey v1\n${origin}\n${cert}\n${device}\n${nonce}`);
  const said = await get(await crypto.subtle.digest('SHA-256', text), passkey, signal);
  if (!said) return null;
  const { clientDataJSON, authenticatorData, signature } = said.response;
  return { client: url64(clientDataJSON), authenticator: url64(authenticatorData), signature: url64(signature) };
};
