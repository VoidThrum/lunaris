// What the mouse and keyboard send, as the agent reads it (input.rs,
// InboundPacket::deserialize; big-endian). No DOM here: tested with node.

/** `KeyboardEvent.code` (where the key is) to the Windows virtual-key code of
 *  that place on a US keyboard, which is what the computer presses. */
export const KEY_TO_VK = {
  "Backspace": 8, "Tab": 9, "Enter": 13, "NumpadEnter": 13,
  "ShiftLeft": 0xA0, "ShiftRight": 0xA1,
  "ControlLeft": 0xA2, "ControlRight": 0xA3, "AltLeft": 0xA4, "AltRight": 0xA5,
  "Pause": 19, "CapsLock": 20, "Escape": 27, "Space": 32, "PageUp": 33,
  "PageDown": 34, "End": 35, "Home": 36, "ArrowLeft": 37, "ArrowUp": 38,
  "ArrowRight": 39, "ArrowDown": 40, "PrintScreen": 44, "Insert": 45,
  "Delete": 46, "Digit0": 48, "Digit1": 49, "Digit2": 50, "Digit3": 51,
  "Digit4": 52, "Digit5": 53, "Digit6": 54, "Digit7": 55, "Digit8": 56,
  "Digit9": 57, "KeyA": 65, "KeyB": 66, "KeyC": 67, "KeyD": 68, "KeyE": 69,
  "KeyF": 70, "KeyG": 71, "KeyH": 72, "KeyI": 73, "KeyJ": 74, "KeyK": 75,
  "KeyL": 76, "KeyM": 77, "KeyN": 78, "KeyO": 79, "KeyP": 80, "KeyQ": 81,
  "KeyR": 82, "KeyS": 83, "KeyT": 84, "KeyU": 85, "KeyV": 86, "KeyW": 87,
  "KeyX": 88, "KeyY": 89, "KeyZ": 90, "MetaLeft": 91, "MetaRight": 92,
  "ContextMenu": 93,
  "Numpad0": 96, "Numpad1": 97, "Numpad2": 98, "Numpad3": 99, "Numpad4": 100,
  "Numpad5": 101, "Numpad6": 102, "Numpad7": 103, "Numpad8": 104, "Numpad9": 105,
  "NumpadMultiply": 106, "NumpadAdd": 107, "NumpadSubtract": 109, "NumpadDecimal": 110,
  "NumpadDivide": 111, "F1": 112, "F2": 113, "F3": 114, "F4": 115, "F5": 116,
  "F6": 117, "F7": 118, "F8": 119, "F9": 120, "F10": 121, "F11": 122, "F12": 123,
  "F13": 124, "F14": 125, "F15": 126, "F16": 127, "F17": 128, "F18": 129,
  "F19": 130, "F20": 131, "F21": 132, "F22": 133, "F23": 134, "F24": 135,
  "NumLock": 144, "ScrollLock": 145, "Semicolon": 186, "Equal": 187, "Comma": 188,
  "Minus": 189, "Period": 190, "Slash": 191, "Backquote": 192, "BracketLeft": 219,
  "Backslash": 220, "BracketRight": 221, "Quote": 222, "IntlBackslash": 226
};

const bytes = (size, write) => {
  const view = new DataView(new ArrayBuffer(size));
  write(view);
  return view.buffer;
};
const i16 = (n) => Math.max(-32768, Math.min(32767, Math.round(n)));

/** The pixel of a display `size` wide that is at `part` (0 to 1) of it. (A
 *  fraction of a whole pixel may come out a hair below it.) */
export const pixel = (part, size) => Math.max(0, Math.min(size - 1, Math.floor(part * size + 1e-6)));

/** Where on the picture, 0 to 1, in pixels of the display it shows: the
 *  computer multiplies by the display's size, divides by what is sent as it,
 *  and drops the rest. With any other size the pointer is a pixel off now and
 *  then. `sequence` orders what the network mixes up. */
export const absolute = (x, y, sequence, size) => bytes(13, (v) => {
  const w = Math.max(1, i16(size.width));
  const h = Math.max(1, i16(size.height));
  v.setUint8(0, 1);
  v.setInt16(1, pixel(x, w));
  v.setInt16(3, pixel(y, h));
  v.setInt16(5, w);
  v.setInt16(7, h);
  v.setUint32(9, sequence >>> 0);
});
export const relative = (dx, dy) => bytes(5, (v) => { v.setUint8(0, 0); v.setInt16(1, i16(dx)); v.setInt16(3, i16(dy)); });

/** `PointerEvent.button` to the agent's: left, middle, right, back, forward. */
export const BUTTONS = [1, 2, 3, 4, 5];
export const button = (number, down) => bytes(3, (v) => { v.setUint8(0, 2); v.setUint8(1, down ? 1 : 0); v.setUint8(2, number); });
export const wheel = (dx, dy) => bytes(5, (v) => { v.setUint8(0, 3); v.setInt16(1, i16(dx)); v.setInt16(3, i16(dy)); });
export const key = (vk, down, modifiers) => bytes(5, (v) => {
  v.setUint8(0, 0);
  v.setUint8(1, down ? 1 : 0);
  v.setUint8(2, modifiers);
  v.setUint16(3, vk);
});
export const modifiersOf = (e) => (e.shiftKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0);

/** Wheel movement in whole notches (120 each); what is left of one is kept
 *  for the next event, so a touchpad's small steps add up. */
export class Wheel {
  constructor() { this.x = 0; this.y = 0; }

  /** A `WheelEvent`: the notches to send, or null. */
  take(deltaX, deltaY, deltaMode) {
    const scale = deltaMode === 1 ? 40 : deltaMode === 2 ? 800 : 1;
    this.x += deltaX * scale;
    this.y += deltaY * scale;
    const nx = Math.trunc(this.x / 100);
    const ny = Math.trunc(this.y / 100);
    if (!nx && !ny) return null;
    this.x -= nx * 100;
    this.y -= ny * 100;
    // Down on the page is towards the user: negative for the computer.
    return [nx * 120, ny ? -ny * 120 : 0];
  }
}

/** Keys and buttons held on the computer: let go when the page stops
 *  getting the keyboard or mouse, since their releases will not come. */
export class Held {
  constructor() { this.keys = []; this.buttons = []; }

  key(vk, down) {
    this.keys = this.keys.filter((k) => k !== vk);
    if (down) this.keys.push(vk);
  }

  button(number, down) {
    this.buttons = this.buttons.filter((b) => b !== number);
    if (down) this.buttons.push(number);
  }

  /** The strokes that let everything go. After Alt one more press and
   *  release: alone it opens a window's menu on Windows, twice closes it. */
  release() {
    const keys = [];
    for (const vk of [...this.keys].reverse()) {
      keys.push([vk, false]);
      if (vk === 0xA4 || vk === 0xA5) keys.push([vk, true], [vk, false]);
    }
    const buttons = this.buttons;
    this.keys = [];
    this.buttons = [];
    return { keys, buttons };
  }
}

/** Where a point of the page is on a picture shown whole in `box` (object-fit
 *  contain): 0 to 1, on the edge when outside. */
export const onPicture = (x, y, box, width, height) => {
  const scale = Math.min(box.width / width, box.height / height);
  const left = box.left + (box.width - width * scale) / 2;
  const top = box.top + (box.height - height * scale) / 2;
  const inside = (v) => Math.max(0, Math.min(1, v));
  return [inside((x - left) / (width * scale)), inside((y - top) / (height * scale))];
};

/** The lines a decoder added to the picture (1080 becomes 1088): shown size. */
export const shownSize = (decoded, picture) => {
  const extra = (d, p) => d - p >= 0 && d - p <= 64;
  return picture && extra(decoded.width, picture.width) && extra(decoded.height, picture.height) ? picture : decoded;
};

/** What to ask of the computer: size of its display, frames and bitrate. */
export const wanted = (quality, display, refresh) => {
  const width = Math.min(display.width, 3840);
  const height = Math.round((display.height * width) / display.width);
  const fps = quality === 'smooth' ? Math.min(120, Math.max(60, refresh)) : Math.min(60, Math.max(30, refresh));
  const full = 15000 * ((width * height) / (1920 * 1080)) * (fps / 60);
  const bitrate = Math.round(full * (quality === 'sharp' ? 2.5 : 1));
  return { width, height, fps, bitrate: Math.max(3000, Math.min(150000, bitrate)) };
};

/** Text as typed on a phone's keyboard. */
export const text = (value) => {
  const utf8 = new TextEncoder().encode(value);
  return bytes(3 + utf8.length, (v) => {
    v.setUint8(0, 1);
    v.setUint16(1, utf8.length);
    utf8.forEach((b, i) => v.setUint8(3 + i, b));
  });
};

/** A long text (pasted) in parts a packet can hold: its length is 16 bits. */
export const pieces = (value) => {
  const all = [...value];
  const out = [];
  for (let i = 0; i < all.length; i += 4000) out.push(all.slice(i, i + 4000).join(''));
  return out;
};

/** What the field phones type into begins with: an empty one does not say
 *  that Backspace was pressed. */
export const BLANK = '\u200b';

/** What changed in that field, as keys: how much to erase, what to write.
 *  (Not the keys pressed: phones do not tell, and correct whole words.) */
export const typed = (before, after) => {
  const a = [...before];
  const b = [...after];
  let same = 0;
  while (same < a.length && same < b.length && a[same] === b[same]) same++;
  return { erase: a.length - same, text: b.slice(same).join('').replaceAll(BLANK, '') };
};

/** The picture zoomed by two fingers: `by` at (x, y), moved by (dx, dy), in a
 *  window of this size that it always fills. */
export const pinched = (zoom, by, x, y, dx, dy, width, height) => {
  const scale = Math.max(1, Math.min(5, zoom.scale * by));
  const k = scale / zoom.scale;
  const within = (v, size) => Math.min(0, Math.max(size - size * scale, v));
  return { scale, x: within(x - (x - zoom.x) * k + dx, width), y: within(y - (y - zoom.y) * k + dy, height) };
};
