// A screen that is dark: whether the picture is black, when that is worth a
// word, and getting it lit and shown again. No DOM here: tested with node.

/** As bright as this is light, also in a picture that was compressed. */
const LIGHT = 24;

/** Whether nothing of it is lit. `pixels`: RGBA, a few of the picture's. */
export const black = (pixels) => {
  for (let i = 0; i < pixels.length; i += 4) if (pixels[i] > LIGHT || pixels[i + 1] > LIGHT || pixels[i + 2] > LIGHT) return false;
  return pixels.length > 0;
};

/** The same number for the same picture. */
export const print = (pixels) => {
  let n = 2166136261;
  for (let i = 0; i < pixels.length; i++) n = Math.imul(n ^ pixels[i], 16777619);
  return n >>> 0;
};

/** Black, and the same black, for so long: the screen may be off. */
export const STILL = 5000;
export class Watch {
  constructor() { this.since = null; this.dismissed = false; }

  /** A look at the picture (null: none). Whether a word about it is due. */
  look(pixels, now) {
    const dark = pixels && black(pixels);
    if (!dark) {
      this.since = null;
      // (Put away once: until there was something to see.)
      if (pixels) this.dismissed = false;
      return false;
    }
    const picture = print(pixels);
    if (this.since === null || picture !== this.picture) { this.since = now; this.picture = picture; }
    return !this.dismissed && now - this.since >= STILL;
  }

  dismiss() { this.dismissed = true; }
}

export const TRIES = 3;
const LIT = 1500;
const LOOK = 250;
/** So long a picture is waited for, and so long a black one may stay it. */
const PICTURE = 8000;
const DARK = 2500;

const CLOCK = { now: () => performance.now(), later: (f, ms) => setTimeout(f, ms), never: (id) => clearTimeout(id) };

/** Lights the screen and gets the picture anew; a few times, not for ever.
 *  `state`: idle, waking, fetching, done, dark (there is a picture, and it is
 *  black) or none (there is no picture). */
export class Wake {
  /** `nudge()`: a key and the mouse, and the computer's own way; `again(n)`:
   *  the picture anew, the n-th try; `look()`: 'picture', 'black' or 'none'
   *  (of what came since `again`); `changed()`. */
  constructor({ nudge, again, look, changed }, clock = CLOCK) {
    Object.assign(this, { nudge, again, look, changed, clock });
    this.state = 'idle';
    this.n = 0;
    this.timer = null;
  }

  running() { return this.state === 'waking' || this.state === 'fetching'; }

  /** Whether it starts: one at a time. */
  start() {
    if (this.running()) return false;
    this.n = 0;
    this.next();
    return true;
  }

  set(state) { this.state = state; this.changed(); }

  wait(ms, work) { this.timer = this.clock.later(work, ms); }

  next() {
    this.n++;
    this.set('waking');
    this.nudge();
    this.wait(LIT, () => {
      this.set('fetching');
      this.again(this.n);
      this.see(this.clock.now(), null);
    });
  }

  see(from, dark) {
    this.wait(LOOK, () => {
      const now = this.clock.now();
      const seen = this.look();
      if (seen === 'picture') { this.set('done'); return; }
      const since = seen === 'black' ? dark ?? now : null;
      const over = since !== null ? now - since >= DARK : now - from >= PICTURE;
      if (!over) this.see(from, since);
      else if (this.n < TRIES) this.next();
      else this.set(seen === 'black' ? 'dark' : 'none');
    });
  }

  /** The session ended, the terminal opened, or the person has read it. */
  stop() {
    this.clock.never(this.timer);
    this.timer = null;
    if (this.state !== 'idle') this.set('idle');
  }
}
