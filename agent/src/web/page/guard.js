// What a program prints is not trusted: a few bytes of it can ask xterm for
// hours of work or for all the memory there is. Counts are brought down to
// what the screen has, a string (a title, say) is cut when it gets too long,
// and what takes long waits its turn behind the rest of the page. xterm
// itself stays as it was published. No DOM here: tested with node.

/** Longer than this nothing but the clipboard (not taken) has any use for. */
export const STRING = 64 * 1024;
/** So long (ms) xterm works before everything else has its turn. */
export const SLICE = 16;
/** Colours set by one string: each is worked into the page by itself. */
const COLOURS = 256;
const COLOUR_TEXT = 16 * 1024;

const MARKS = 32;

const TEXT = 0;
const ESC = 1;
const OSC = 2;
const OTHER = 3;

/** Bytes for xterm, with no string in them longer than STRING. Cut ones are
 *  cancelled (CAN), and the rest of them goes nowhere. Where a string begins
 *  and ends is what xterm's parser has it. */
export class Strings {
  constructor() {
    this.state = TEXT;
    this.length = 0;
    this.lead = false;
  }

  take(data) {
    let out = null;
    let n = 0;
    for (let i = 0; i < data.length; i++) {
      const b = data[i];
      const cut = this.length > STRING;
      // C1 controls, in UTF-8.
      const c1 = this.lead && b >= 0x80 && b <= 0x9f ? b : 0;
      this.lead = b === 0xc2;
      let keep = true;
      if (c1) {
        this.begin(c1 === 0x9d ? OSC : [0x90, 0x98, 0x9e, 0x9f].includes(c1) ? OTHER : TEXT);
        // (Its first byte went with what was cut.)
        if (cut) { out ??= this.copy(data, n); out[n++] = 0xc2; }
      } else if (b === 0x18 || b === 0x1a) this.begin(TEXT);
      else if (b === 0x1b) this.begin(ESC);
      else if (this.state === ESC) {
        if (b >= 0x20 && b < 0x7f) this.begin(b === 0x5d ? OSC : [0x50, 0x58, 0x5e, 0x5f].includes(b) ? OTHER : TEXT);
      } else if (this.state === OSC && b === 7) {
        keep = !cut;
        this.begin(TEXT);
      } else if (this.state !== TEXT && ++this.length > STRING) {
        keep = false;
        // (As long as it came in, and one byte for each that is left out.)
        out ??= this.copy(data, n);
        if (!cut) out[n++] = 0x18;
      }
      if (!keep) out ??= this.copy(data, n);
      if (keep) { if (out) out[n] = b; n++; }
    }
    return out ? out.slice(0, n) : data;
  }

  copy(data, n) {
    const out = new Uint8Array(data.length + 2);
    out.set(data.subarray(0, n));
    return out;
  }

  begin(state) {
    this.state = state;
    this.length = 0;
  }
}

/** Everything xterm does something for. The ones with a name repeat: so often
 *  as the screen has lines (rows) or columns (cols) at most. */
const CSI = [
  ['@', 'insertChars', 'cols'], [' @', 'scrollLeft', 'cols'], [' A', 'scrollRight', 'cols'], ['I', 'cursorForwardTab', 'cols'], ['Z', 'cursorBackwardTab', 'cols'],
  ['P', 'deleteChars', 'cols'], ['X', 'eraseChars', 'cols'], ["'}", 'insertColumns', 'cols'], ["'~", 'deleteColumns', 'cols'],
  ['L', 'insertLines', 'rows'], ['M', 'deleteLines', 'rows'], ['S', 'scrollUp', 'rows'], ['T', 'scrollDown', 'rows'], ['b', 'repeatPrecedingCharacter', 'cells'],
  ...['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'K', '?K', '`', 'a', 'c', '>c', 'd', 'e', 'f', 'g', 'h', '?h', 'l', '?l', 'm', 'n', '?n', '!p', ' q', 'r', 's', 't', 'u', '"q', '$p', '?$p'].map((id) => [id]),
];
const ESCAPES = ['7', '8', 'D', 'E', 'H', 'M', 'c', '#8'];
const COLOUR = [4, 10, 11, 12, 104, 110, 111, 112];

const named = (id) => {
  const prefix = /^[?>]/.exec(id)?.[0];
  const final = id.at(-1);
  const intermediates = id.slice(prefix ? 1 : 0, -1);
  return { final, ...(prefix && { prefix }), ...(intermediates && { intermediates }) };
};

/** Where marks end up, whichever way they came: on the cell. (The lines of all
 *  terminals are of one kind; it is done once.) */
const FULL = Symbol('full');
const bound = (line) => {
  const kind = Object.getPrototypeOf(line);
  if (kind[FULL]) return;
  const add = kind.addCodepointToCell;
  kind.addCodepointToCell = function addCodepointToCell(index, ...more) {
    if (this.getString(index).length <= 2 * MARKS) add.call(this, index, ...more);
  };
  kind[FULL] = true;
};

/** Guards a terminal. Gives what ends it (before the terminal is disposed). */
export const guard = (term) => {
  let since = performance.now();
  let timer = null;
  let over = false;
  /** xterm's own handler comes next: now, or after the page had its turn. */
  const turn = () => {
    if (over || performance.now() - since < SLICE) return false;
    return new Promise((go) => { timer = setTimeout(() => { since = performance.now(); go(false); }); });
  };
  /** How much the cells hold that a repeat may read. */
  const held = () => {
    const { buffer } = term;
    const line = buffer.active.getLine(buffer.active.baseY + buffer.active.cursorY);
    const x = buffer.active.cursorX;
    return Math.max(1, ...[x - 2, x - 1, x].map((i) => line?.getCell(i)?.getChars().length ?? 1));
  };
  const cells = () => Math.max(1, Math.floor((term.rows * term.cols) / held()));
  const core = term._core._inputHandler;
  bound(term._core.buffer.lines.get(0));
  const most = { cols: () => term.cols, rows: () => term.rows, cells };
  for (const [id, name, unit] of CSI) {
    term.parser.registerCsiHandler(named(id), (params) => {
      if (!name) return turn();
      // (Whatever the count: one that says none repeats once.)
      if (unit === 'cells' && held() > 2 + 2 * MARKS) return true;
      const n = typeof params[0] === 'number' ? params[0] : 1;
      // (Small counts everybody uses are not looked at any further.)
      const limit = n > 1 ? most[unit]() : 1;
      if (n <= limit) return turn();
      const work = () => { core[name]({ params: [limit], length: 1 }); return true; };
      const wait = turn();
      return wait ? wait.then(work) : work();
    });
  }
  // (Erasing up to the last cell of a full screen: its line is there already,
  // and xterm fails at the one after it.)
  for (const [id, only] of [['J', false], ['?J', true]]) {
    term.parser.registerCsiHandler(named(id), (params) => {
      const work = () => {
        try { core.eraseInDisplay({ params, length: params.length }, only); } catch { /* that one */ }
        return true;
      };
      const wait = turn();
      return wait ? wait.then(work) : work();
    });
  }
  // What it fails at otherwise ends the piece it is in, not the terminal: it
  // would never go on by itself.
  const parse = core.parse;
  core.parse = (...more) => {
    try { return parse.apply(core, more); } catch (e) {
      console.warn(e);
      core._parser.reset();
      core._parseStack.paused = false;
      return undefined;
    }
  };
  // Marks on one character: more than anybody writes are left out (they would
  // all have to be laid out again each time the line is drawn).
  const print = core.print;
  let marks = 0;
  core.print = (data, start, end) => {
    let n = start;
    for (let i = start; i < end; i++) {
      const code = data[i];
      if (code < 0x300 || term._core.unicodeService.wcwidth(code)) marks = 0;
      else if (++marks > MARKS) continue;
      data[n++] = code;
    }
    print.call(core, data, start, n);
  };
  for (const id of ESCAPES) term.parser.registerEscHandler(named(id), turn);
  for (const id of COLOUR) {
    term.parser.registerOscHandler(id, (text) => {
      if (text.length > COLOUR_TEXT || text.split(';').length > COLOURS * 2) return true;
      return turn();
    });
  }
  return () => { over = true; clearTimeout(timer); };
};
