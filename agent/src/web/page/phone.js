// Phones and tablets: touch, the pointer drawn over the picture, the bar at
// the bottom, the sheet, and the keys a phone's keyboard lacks. As Lunaris has
// it (web/src/components/StreamPlayer.tsx).
import * as input from './input.js';
import { t } from './text.js';
import { TouchGestures, centered, fitBox, keptOver } from './touch.js';

const $ = (id) => document.getElementById(id);
const setting = (name, otherwise) => { try { return localStorage.getItem(`lm_${name}`) ?? otherwise; } catch { return otherwise; } };
const keep = (name, value) => { try { localStorage.setItem(`lm_${name}`, value); } catch { /* private window */ } };

/** A click lands this far above the finger, when wanted. */
const ABOVE = 40;
const MODIFIERS = { meta: [91, 8], shift: [0xA0, 1], ctrl: [0xA2, 2], alt: [0xA4, 4] };
/** The keys bar, in order. The first ones are seen without sliding the row. */
const KEYS = [
  ['Win', 'meta'], ['Esc', 27], ['Tab', 9], ['Shift', 'shift'], ['Ctrl', 'ctrl'], ['Alt', 'alt'], ['Del', 46],
  ['←', 37], ['↑', 38], ['↓', 40], ['→', 39], ['Home', 36], ['End', 35], ['PgUp', 33], ['PgDn', 34], ['Ins', 45],
  ...Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, 112 + i]),
];
/** What a phone's keyboard, or one connected to it, reports as keys. */
const SPECIAL = {
  Backspace: 8, Tab: 9, Enter: 13, Escape: 27, PageUp: 33, PageDown: 34, End: 35, Home: 36,
  ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Insert: 45, Delete: 46,
  F1: 112, F2: 113, F3: 114, F4: 115, F5: 116, F6: 117, F7: 118, F8: 119, F9: 120, F10: 121, F11: 122, F12: 123,
};

export class Phone {
  constructor(viewer, on) {
    this.viewer = viewer;
    this.on = on;
    this.stage = $('stage');
    this.mode = setting('touch', 'trackpad') === 'direct' ? 'direct' : 'trackpad';
    /** Where the pointer is on the picture, 0 to 1. */
    this.at = { x: 0.5, y: 0.5 };
    this.touched = -Infinity;
    this.mouse = false;
    this.modifiers = new Set();
    this.rest = { x: 0, y: 0 };
    this.gestures = new TouchGestures(this.mode, this.actions());
    this.look();
    this.touch();
    this.bar();
    this.keyboard();
    this.setMode(this.mode);
  }

  /** Whether the controls for touch are shown: a finger is what this device
   *  has, or the window is as narrow as a phone. */
  look() {
    const phone = matchMedia('(pointer: coarse), (max-width: 768px)');
    const apply = () => { $('session').classList.toggle('phone', phone.matches); this.fit(); };
    this.on(phone, 'change', apply);
    this.on(window, 'resize', () => this.fit());
    this.watch = new ResizeObserver(() => this.fit());
    this.watch.observe(this.stage);
    apply();
  }

  // ---- The picture and the pointer ----

  area() { return { width: this.stage.clientWidth, height: this.stage.clientHeight }; }

  picture() {
    const v = this.viewer;
    const size = v.shown?.width ? v.shown : { width: v.video.videoWidth, height: v.video.videoHeight };
    return size.width ? size : null;
  }

  box() {
    const picture = this.picture();
    const area = this.area();
    return picture && area.width && area.height ? fitBox(area.width, area.height, picture) : null;
  }

  show(zoom) {
    this.viewer.zoom = zoom;
    this.viewer.place();
    this.draw();
  }

  zoomTo(scale, x, y) {
    const box = this.box();
    this.show(box ? keptOver(scale, x, y, this.area(), box) : { scale: 1, x: 0, y: 0 });
  }

  center(scale) {
    const box = this.box();
    this.show(box ? centered(scale, this.at, this.area(), box) : { scale: 1, x: 0, y: 0 });
  }

  /** The window or the picture changed its size. */
  fit() {
    const { scale, x, y } = this.viewer.zoom;
    if (this.mode === 'trackpad' && !this.mouse) this.center(scale);
    else this.zoomTo(scale, x, y);
  }

  send() { this.viewer.out('mouse_absolute', this.viewer.position([this.at.x, this.at.y]), true); }

  /** A point of the window, on the picture. */
  moveTo(x, y) {
    const p = this.viewer.at({ clientX: x, clientY: this.above ? y - ABOVE : y });
    if (!p) return;
    this.at = { x: p[0], y: p[1] };
    this.send();
    this.draw();
  }

  /** Before a button, in the same channel: it must not overtake the pointer. */
  button(number, down) {
    this.viewer.out('mouse_reliable', this.viewer.position([this.at.x, this.at.y]));
    this.viewer.button(number, down);
  }

  /** The computer's pointer: where it is while nobody touches, and its shape. */
  host(c, shape) {
    const picture = this.picture();
    if (picture && c.visible && performance.now() - this.touched > 600) {
      const part = (v, size) => Math.max(0, Math.min(1, v / size));
      this.at = { x: part(c.x, picture.width), y: part(c.y, picture.height) };
    }
    if (shape) {
      this.hot = shape;
      const image = $('pointerImage');
      image.src = shape.url;
      image.hidden = false;
      $('pointerArrow').toggleAttribute('hidden', true);
    }
    this.draw();
  }

  draw() {
    const pointer = $('pointer');
    const box = this.box();
    const wanted = this.mode === 'trackpad' && !this.mouse && box && $('session').classList.contains('phone');
    pointer.hidden = !wanted;
    if (!wanted) return;
    const { scale, x, y } = this.viewer.zoom;
    const left = x + scale * (box.x + this.at.x * box.w) - (this.hot?.x ?? 0);
    const top = y + scale * (box.y + this.at.y * box.h) - (this.hot?.y ?? 0);
    pointer.style.transform = `translate(${left}px, ${top}px)`;
  }

  // ---- Touch ----

  actions() {
    return {
      moveBy: (dx, dy) => {
        const box = this.box();
        if (!box) return;
        const { scale } = this.viewer.zoom;
        // As far as the finger on the picture, a bit further on fast swipes.
        const speed = Math.hypot(dx, dy);
        const gain = speed > 6 ? Math.min(2, 1 + (speed - 6) * 0.05) : 1;
        const part = (v) => Math.max(0, Math.min(1, v));
        this.at = { x: part(this.at.x + (dx * gain) / (scale * box.w)), y: part(this.at.y + (dy * gain) / (scale * box.h)) };
        this.send();
        // Zoomed in: the picture moves, the pointer stays in the middle.
        if (scale > 1) this.center(scale);
        else this.draw();
      },
      moveTo: (x, y) => this.moveTo(x, y),
      button: (number, down) => this.button(number, down),
      scroll: (dx, dy) => {
        // A notch per 30 px of finger travel; the content follows the fingers.
        this.rest.x -= dx;
        this.rest.y += dy;
        const sx = Math.trunc(this.rest.x / 30);
        const sy = Math.trunc(this.rest.y / 30);
        this.rest.x -= sx * 30;
        this.rest.y -= sy * 30;
        if (sx || sy) this.viewer.out('mouse_reliable', input.wheel(sx * 120, sy * 120));
      },
      pan: (dx, dy) => {
        const { scale, x, y } = this.viewer.zoom;
        if (scale > 1) this.zoomTo(scale, x + dx, y + dy);
      },
      pinchStart: (mid) => { this.pinch = { ...this.viewer.zoom, mid }; },
      pinch: (ratio, mid) => {
        const from = this.pinch;
        if (!from) return;
        const scale = Math.max(1, Math.min(5, from.scale * ratio));
        if (this.mode === 'trackpad') { this.center(scale); return; }
        // What was under the fingers stays under them.
        const o = this.stage.getBoundingClientRect();
        const lx = (from.mid.x - o.left - from.x) / from.scale;
        const ly = (from.mid.y - o.top - from.y) / from.scale;
        this.zoomTo(scale, mid.x - o.left - scale * lx, mid.y - o.top - scale * ly);
      },
      pinchEnd: () => { this.pinch = null; },
      haptic: (ms) => { try { navigator.vibrate?.(ms); } catch { /* not there */ } },
    };
  }

  touch() {
    const points = (list) => [...list].map((p) => ({ id: p.identifier, x: p.clientX, y: p.clientY }));
    const handle = (what) => (e) => {
      // No mouse events made of it, no scrolling or zooming of the page.
      e.preventDefault();
      this.touched = performance.now();
      this.mouse = false;
      what(points(e.touches));
    };
    const g = this.gestures;
    this.on(this.stage, 'touchstart', handle((p) => { this.viewer.menu(false); this.viewer.keys.open(false); g.start(p); }), { passive: false });
    this.on(this.stage, 'touchmove', handle((p) => g.move(p)), { passive: false });
    this.on(this.stage, 'touchend', handle((p) => { g.end(p); this.viewer.heard(); }), { passive: false });
    this.on(this.stage, 'touchcancel', handle((p) => g.end(p, true)), { passive: false });
    // A mouse on a tablet: the pointer is the system's. (Browsers make mouse
    // moves up when the layout changes: those go nowhere, and phones have no
    // mouse at all.)
    const fine = matchMedia('(any-pointer: fine)');
    this.on(this.stage, 'pointermove', (e) => {
      if (this.mouse || e.pointerType !== 'mouse' || !fine.matches || !(e.movementX || e.movementY) || performance.now() - this.touched < 1000) return;
      this.mouse = true;
      this.draw();
    });
  }

  reset() { this.gestures.reset(); }

  setMode(mode) {
    this.gestures.reset();
    this.gestures.mode = mode;
    this.mode = mode;
    keep('touch', mode);
    const trackpad = mode === 'trackpad';
    const name = trackpad ? t('Chuột cảm ứng') : t('Chạm trực tiếp');
    $('touchMode').classList.toggle('active', trackpad);
    $('touchMode').title = name;
    $('touchMode').setAttribute('aria-label', name);
    $('modeTrackpad').setAttribute('aria-checked', String(trackpad));
    $('modeDirect').setAttribute('aria-checked', String(!trackpad));
    for (const e of document.querySelectorAll('[data-mode]')) e.hidden = e.dataset.mode !== mode;
    this.above = !trackpad && $('above').checked;
    this.fit();
  }

  // ---- The bar at the bottom, and the sheet ----

  sheet(open) { $('sheet').hidden = !open; }

  bar() {
    const { on, viewer } = this;
    $('above').checked = setting('above', 'true') !== 'false';
    on($('above'), 'change', () => { keep('above', String($('above').checked)); this.above = this.mode === 'direct' && $('above').checked; });
    on($('touchMode'), 'click', () => { this.setMode(this.mode === 'trackpad' ? 'direct' : 'trackpad'); viewer.tell($('touchMode').title); });
    on($('modeTrackpad'), 'click', () => this.setMode('trackpad'));
    on($('modeDirect'), 'click', () => this.setMode('direct'));
    on($('more'), 'click', () => this.sheet($('sheet').hidden));
    on($('sheet'), 'click', (e) => { if (e.target === $('sheet')) this.sheet(false); });
    on($('sheetClose'), 'click', () => this.sheet(false));
    const settings = () => { this.sheet(false); viewer.menu($('menu').hidden); };
    on($('settings'), 'click', settings);
    on($('sheetSettings'), 'click', settings);
    on($('resetZoom'), 'click', () => { this.sheet(false); this.show({ scale: 1, x: 0, y: 0 }); });
    const footer = (shown) => { $('footer').hidden = !shown; $('pull').hidden = shown; };
    footer(true);
    on($('hideFooter'), 'click', () => footer(false));
    on($('pull'), 'click', () => footer(true));
    for (const [from, to] of [['phoneLeave', 'leave'], ['sheetLeave', 'leave'], ['phoneFull', 'full'], ['sheetFull', 'full'], ['phoneSound', 'sound'], ['sheetSound', 'sound']]) {
      on($(from), 'click', () => { if (from.startsWith('sheet')) this.sheet(false); $(to).click(); });
    }
    // Phones whose browser shows only videos in full screen (iPhone).
    for (const id of ['phoneFull', 'sheetFull']) $(id).hidden = !document.fullscreenEnabled;
    let timer = null;
    let last = null;
    const measure = async () => {
      const s = await viewer.stats();
      const secs = last && s.at > last.at ? (s.at - last.at) / 1000 : 0;
      if (secs) {
        $('stats').textContent = [
          `${s.width}×${s.height}`,
          `${Math.round((s.decoded - last.decoded) / secs)} FPS`,
          `${(((s.bytes - last.bytes) * 8) / secs / 1e6).toFixed(1)} Mbps`,
          s.rttMs === undefined ? '' : `${Math.round(s.rttMs)} ms`,
          s.encoder ?? '',
        ].filter(Boolean).join('  ');
      }
      last = s;
    };
    const stats = (shown) => {
      clearInterval(timer);
      last = null;
      $('stats').hidden = !shown;
      $('statsButton').classList.toggle('active', shown);
      $('stats').textContent = '';
      if (shown) { measure(); timer = setInterval(measure, 1000); }
    };
    stats(setting('stats', '') === '1');
    on($('statsButton'), 'click', () => { const shown = $('stats').hidden; keep('stats', shown ? '1' : ''); stats(shown); });
    this.over = () => { clearInterval(timer); this.sheet(false); this.closeKeyboard(); };
  }

  end() { this.watch.disconnect(); this.over(); this.reset(); }

  // ---- Keyboard ----

  /** Presses and lets go of a key, with what is on in the keys bar (and
   *  `extra`): the modifiers apply to one key. */
  press(vk, extra = []) {
    const held = Object.keys(MODIFIERS).filter((m) => this.modifiers.has(m) || extra.includes(m));
    const bits = held.reduce((all, m) => all | MODIFIERS[m][1], 0);
    for (const m of held) this.viewer.key(MODIFIERS[m][0], true, bits);
    this.viewer.key(vk, true, bits);
    this.viewer.key(vk, false, bits);
    for (const m of held.reverse()) this.viewer.key(MODIFIERS[m][0], false, 0);
    this.modifiers.clear();
    this.marks();
  }

  marks() {
    for (const b of $('keysRow').children) if (b.dataset.modifier) b.setAttribute('aria-pressed', String(this.modifiers.has(b.dataset.modifier)));
  }

  /** Typed text: a shortcut when Ctrl, Alt or Win is on (Ctrl+C), else text. */
  type(text) {
    if (['ctrl', 'alt', 'meta'].some((m) => this.modifiers.has(m)) && /^[a-z0-9]$/i.test(text)) {
      this.press(text.toUpperCase().charCodeAt(0));
      return;
    }
    for (const part of text.split(/(\n)/)) {
      if (part === '\n') this.press(13);
      else for (const piece of input.pieces(part)) this.viewer.out('keyboard', input.text(piece));
    }
  }

  openKeyboard() {
    this.sheet(false);
    const typing = $('typing');
    typing.value = input.BLANK;
    typing.focus();
    typing.setSelectionRange(1, 1);
  }

  closeKeyboard() { $('typing').blur(); }

  keyboard() {
    const { on, viewer } = this;
    const typing = $('typing');
    $('keysRow').replaceChildren(...KEYS.map(([label, what]) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = label;
      if (typeof what === 'string') {
        b.dataset.modifier = what;
        b.setAttribute('aria-pressed', 'false');
        on(b, 'click', () => { if (!this.modifiers.delete(what)) this.modifiers.add(what); this.marks(); });
      } else on(b, 'click', () => this.press(what));
      return b;
    }));
    const all = document.createElement('button');
    all.type = 'button';
    all.textContent = t('Gửi phím…');
    on(all, 'click', () => viewer.keys.open(true));
    $('keysRow').append(all);

    // (Or a button would take the focus, and the keyboard go, before the click.)
    on($('keysBar'), 'mousedown', (e) => e.preventDefault());
    on($('keys'), 'pointerdown', (e) => e.preventDefault());
    on($('keys'), 'click', () => { if (document.activeElement === typing) this.closeKeyboard(); else this.openKeyboard(); });
    on($('sheetKeys'), 'click', () => this.openKeyboard());
    on($('hideKeys'), 'click', () => this.closeKeyboard());

    let before = input.BLANK;
    on(typing, 'focus', () => { before = input.BLANK; this.keysShown(true); });
    on(typing, 'blur', () => { this.modifiers.clear(); this.marks(); this.keysShown(false); });
    on(typing, 'keydown', (e) => {
      const vk = SPECIAL[e.key];
      if (!vk || e.isComposing) return;
      e.preventDefault();
      this.press(vk);
    });
    on(typing, 'input', (e) => {
      const { erase, text } = input.typed(before, typing.value);
      before = typing.value;
      for (let i = 0; i < erase; i++) this.press(8);
      if (text) this.type(text);
      // Never empty (an empty one says nothing of Backspace), never long.
      if (!e.isComposing && (!typing.value.startsWith(input.BLANK) || typing.value.length > 200)) {
        typing.value = input.BLANK;
        before = input.BLANK;
      }
    });
    if (window.visualViewport) for (const name of ['resize', 'scroll']) on(window.visualViewport, name, () => this.free());
  }

  keysShown(shown) {
    $('session').classList.toggle('typing', shown);
    $('keys').classList.toggle('active', shown);
    this.free();
  }

  /** With the keyboard open the session takes what it leaves free: not every
   *  phone makes the page smaller for it. */
  free() {
    const vv = window.visualViewport;
    const open = $('session').classList.contains('typing') && vv;
    $('session').style.top = open ? `${Math.max(0, Math.round(vv.offsetTop))}px` : '';
    $('session').style.bottom = open ? 'auto' : '';
    $('session').style.height = open ? `${Math.round(vv.height)}px` : '';
    this.fit();
  }
}
