// The terminal: a shell of the computer, as text, over the picture. What runs
// in it can draw characters in this panel and nothing else.
import { guard, Strings } from './guard.js';
import { Shell, RESIZE_PAUSE, clean, fitting, modified, sequence } from './shell.js';
import { t } from './text.js';

const $ = (id) => document.getElementById(id);
const setting = (name, otherwise) => { try { return localStorage.getItem(`lm_${name}`) ?? otherwise; } catch { return otherwise; } };
const keep = (name, value) => { try { localStorage.setItem(`lm_${name}`, value); } catch { /* private window */ } };
const utf8 = (text) => new TextEncoder().encode(text);

const FONT = 'ui-monospace, "Cascadia Mono", Menlo, Consolas, "DejaVu Sans Mono", "Liberation Mono", monospace';
const THEME = { background: '#0b1a16', foreground: '#e6f0ec', cursor: '#ffd166', cursorAccent: '#0b1a16', selectionBackground: '#2b6a59', black: '#14231f', blue: '#5b8fd6', magenta: '#a77fb0', brightBlack: '#7d8f88' };
const FONTS = [8, 28];
/** xterm leaves this much for its scrollbar. */
const SCROLLBAR = 14;
/** The keys row: what is on it, what it sends. */
const KEYS = [
  ['Esc', '\x1b'], ['Tab', '\t'], ['Ctrl', 'ctrl'], ['Alt', 'alt'], ['←', 'left'], ['↑', 'up'], ['↓', 'down'], ['→', 'right'],
  ['Ctrl+C', '\x03'], ['Home', 'home'], ['End', 'end'], ['PgUp', 'pgup'], ['PgDn', 'pgdn'], ['|', '|'], ['~', '~'], ['/', '/'], ['-', '-'],
];
/** Operating system commands xterm would act on: titles (0, 1, 2), links (8),
 *  the clipboard (52). Taken, and nothing done. */
const UNHEARD = [0, 1, 2, 8, 52];

const BUSY = () => t('Máy kia đang bận với một Terminal khác. Đợi vài giây rồi thử lại.');
const REFUSED = {
  off: () => t('Máy kia đang tắt Terminal cho thiết bị này. Ngắt kết nối, rồi ở máy đó mở PhoLink, tìm thiết bị này trong danh sách thiết bị và chọn “Hỏi mỗi lần” hoặc “Luôn cho” ở mục Terminal.'),
  denied: () => t('Người ở máy kia không cho mở Terminal. Nếu họ vừa từ chối thì đợi ít phút mới hỏi lại được.'),
  timeout: () => t('Không ai ở máy kia trả lời.'),
  unattended: () => t('Không có ai ở máy kia để cho phép.'),
  busy: BUSY,
  unavailable: () => t('Máy kia không mở được Terminal.'),
  silent: () => t('Máy kia không trả lời.'),
};

/** xterm puts <style> elements into the page while it opens, and a style
 *  attribute on coloured text: this page's rules (style-src 'self') allow
 *  neither. What it would put there goes into sheets made here instead, as
 *  those rules allow. xterm itself stays as it was published. */
const opened = (term, host) => {
  const sheets = [];
  document.createElement = function createElement(name, ...more) {
    if (name !== 'style') return Document.prototype.createElement.call(document, name, ...more);
    const sheet = new CSSStyleSheet();
    sheets.push(sheet);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    const stand = Document.prototype.createElement.call(document, 'span');
    stand.hidden = true;
    Object.defineProperty(stand, 'textContent', { get: () => '', set: (css) => sheet.replaceSync(css) });
    return stand;
  };
  try { term.open(host); } finally { delete document.createElement; }
  const rows = term._core._renderService._renderer.value._rowFactory;
  rows._addStyle = (element, css) => { element.style.cssText += `;${css}`; };
  return () => { document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => !sheets.includes(s)); };
};

let loading = null;
/** Fetched when it is opened first: whoever does not use it pays nothing. */
const load = () => {
  loading ??= (async () => {
    const style = document.createElement('link');
    style.rel = 'stylesheet';
    style.href = './xterm.css';
    const styled = new Promise((done, fail) => { style.onload = done; style.onerror = () => { style.remove(); fail(new Error('xterm.css')); }; });
    document.head.append(style);
    const [xterm, unicode] = await Promise.all([import('./xterm.js'), import('./xterm-unicode11.js'), styled]);
    return { Xterm: xterm.Terminal, Unicode: unicode.Unicode11Addon };
  })().catch((e) => { loading = null; throw e; });
  return loading;
};

export class Terminal {
  /** `offered`: "off", "ask" or "always"; anything else is a computer without. */
  constructor(viewer, on, offered) {
    this.viewer = viewer;
    this.on = on;
    this.allowed = offered;
    this.shown = false;
    this.mods = new Set();
    this.font = Number(setting('term_font', matchMedia('(pointer: coarse)').matches ? '12' : '14')) || 14;
    this.shell = new Shell({
      send: (action, fields) => viewer.send('Terminal', { target_id: 'this', action, ...fields }),
      begin: () => this.make(),
      draw: (data, done) => { this.used = true; this.term.write(this.strings.take(data), done); },
      changed: () => this.look(),
    });
    for (const id of ['terminalButton', 'phoneTerminal']) {
      $(id).hidden = !['off', 'ask', 'always'].includes(offered);
      on($(id), 'click', () => this.show());
    }
    this.wire();
    this.say('');
    this.hide();
    this.look();
  }

  // ---- The panel ----

  wire() {
    const { on } = this;
    const panel = $('term');
    // (A button would take the focus, and the on-screen keyboard go.)
    on(panel, 'mousedown', (e) => { if (!$('termHost').contains(e.target) && e.target !== $('termText')) e.preventDefault(); });
    on($('termHide'), 'click', () => this.hide());
    on($('termEnd'), 'click', () => this.shell.close());
    on($('termAgain'), 'click', () => this.open());
    on($('termSmaller'), 'click', () => this.sized(this.font - 1));
    on($('termBigger'), 'click', () => this.sized(this.font + 1));
    on($('termCompose'), 'click', () => this.compose($('termForm').hidden));
    on($('termForm'), 'submit', (e) => { e.preventDefault(); this.write(true); });
    on($('termInsert'), 'click', () => this.write(false));
    on($('termText'), 'keydown', (e) => {
      if (e.isComposing) return;
      if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); this.write(true); }
      if (e.key === 'Escape') this.compose(false);
    });
    $('termText').value = '';
    this.compose(false);
    this.keys();
    // Pasted here, cleaned, then xterm's own way of pasting.
    on($('termHost'), 'paste', (e) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      this.paste(e.clipboardData?.getData('text/plain') ?? '');
    }, { capture: true });
    this.keyboards();
    this.watch = new ResizeObserver(() => this.later());
    this.watch.observe($('termHost'));
    if (window.visualViewport) for (const name of ['resize', 'scroll']) on(window.visualViewport, name, () => this.free());
    this.touch();
  }

  keys() {
    const { on } = this;
    const button = (label, work) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.textContent = label;
      on(b, 'click', work);
      return b;
    };
    $('termKeys').replaceChildren(...KEYS.map(([label, key]) => {
      if (key !== 'ctrl' && key !== 'alt') return button(label, () => this.press(key));
      const b = button(label, () => { if (!this.mods.delete(key)) this.mods.add(key); this.marks(); });
      b.dataset.modifier = key;
      return b;
    }), button(t('Dán'), () => this.fromClipboard()));
    this.marks();
  }

  marks() {
    for (const b of $('termKeys').children) if (b.dataset.modifier) b.setAttribute('aria-pressed', String(this.mods.has(b.dataset.modifier)));
  }

  /** While it is shown nothing goes to the screen of the computer: the rest
   *  of the page is inert, and the viewer sends no input. */
  under(inert) {
    for (const e of $('session').children) if (e !== $('term') && e !== $('hint')) e.inert = inert;
  }

  show() {
    const { viewer } = this;
    if (!this.shown) {
      viewer.menu(false);
      viewer.chat.open(false);
      viewer.keys.under();
      viewer.phone.sheet(false);
      viewer.phone.closeKeyboard();
      viewer.phone.reset();
      document.exitPointerLock?.();
      viewer.letGo();
      this.shown = true;
      $('term').hidden = false;
      this.under(true);
      this.free();
    }
    if (this.allowed === 'off' && this.shell.in('idle')) this.look();
    else if (this.shell.in('idle', 'refused', 'ended')) this.open();
    else this.fit();
    this.focus();
  }

  hide() {
    const was = this.shown;
    this.shown = false;
    $('term').hidden = true;
    this.under(false);
    this.mods.clear();
    this.marks();
    if (was && !this.viewer.stop.signal.aborted) this.viewer.video.focus();
  }

  focus() { if (this.shown) this.term?.focus(); }

  /** The on-screen keyboard must not cover the prompt. */
  free() {
    const vv = window.visualViewport;
    const follow = this.shown && vv && vv.scale === 1 && $('session').classList.contains('phone');
    $('term').style.top = follow ? `${Math.max(0, Math.round(vv.offsetTop))}px` : '';
    $('term').style.height = follow ? `${Math.round(vv.height)}px` : '';
    $('term').style.bottom = follow ? 'auto' : '';
    this.later();
  }

  say(text) {
    clearTimeout(this.saying);
    $('termNote').textContent = text;
    if (text) this.saying = setTimeout(() => this.say(''), 6000);
  }

  /** What the state is, in words, and what can be done about it. */
  look() {
    const { state, why } = this.shell;
    const off = this.allowed === 'off' && state === 'idle';
    const text = this.failed ? t('Trình duyệt không tải được Terminal. Tải lại trang rồi thử lại.')
      : off ? REFUSED.off()
        : state === 'connecting' ? t('Terminal mở khi có hình từ máy kia.')
          : state === 'opening' ? t('Đang mở Terminal…')
            : state === 'waiting' ? t('Chờ người ở máy kia cho phép mở Terminal…')
              : state === 'lost' ? t('Mất kết nối. Khi nối lại được, Terminal tự mở lại.')
                : state === 'closing' ? t('Đang kết thúc Terminal…')
                  : state === 'refused' ? REFUSED[why]()
                    : state === 'ended' ? (why === 'exit' ? t('Chương trình trong Terminal đã thoát.') : t('Terminal đã kết thúc.')) : '';
    $('termWhat').textContent = text;
    $('termNotice').hidden = !text;
    $('termAgain').hidden = !(off || this.failed || this.shell.in('refused', 'ended'));
    $('termAgain').textContent = off || state === 'refused' ? t('Thử lại') : t('Mở lại');
    $('termEnd').disabled = !this.shell.in('connecting', 'opening', 'waiting', 'open', 'lost');
    $('termState').textContent = state === 'open' ? t('đang mở') : '';
    $('term').classList.toggle('live', state === 'open');
    for (const id of ['terminalButton', 'phoneTerminal']) $(id).classList.toggle('active', this.shell.alive());
    if (state === 'ended' && !this.shown && !this.viewer.stop.signal.aborted) this.viewer.tell(text);
    // (Keyboards other than the panel's own come back to it.)
    if (this.shown && state === 'open') this.focus();
  }

  // ---- xterm ----

  async open() {
    this.failed = false;
    if (!this.parts) {
      const text = $('termWhat');
      $('termNotice').hidden = false;
      $('termAgain').hidden = true;
      text.textContent = t('Đang mở Terminal…');
      try { this.parts = await load(); } catch (e) {
        console.error(e);
        this.failed = true;
        this.look();
        return;
      }
      if (this.viewer.stop.signal.aborted) return;
    }
    try { if (!this.term) this.make(); else this.fit(); } catch (e) {
      console.error(e);
      this.failed = true;
      this.look();
      return;
    }
    this.shell.open();
    this.focus();
  }

  /** An empty screen: nothing of a shell before is left, also not its modes. */
  make() {
    if (this.term && !this.used) { this.fit(); this.focus(); return; }
    this.drop();
    const { Xterm, Unicode } = this.parts;
    const term = new Xterm({
      allowProposedApi: true, // (Only to choose the widths of Unicode 11.)
      cols: this.shell.size.cols,
      rows: this.shell.size.rows,
      fontFamily: FONT,
      fontSize: this.font,
      theme: THEME,
      scrollback: 5000,
      cursorBlink: !matchMedia('(prefers-reduced-motion: reduce)').matches,
      linkHandler: { activate: () => {}, allowNonHttpProtocols: false },
      logLevel: 'off',
      rightClickSelectsWord: false,
    });
    this.term = term;
    this.used = false;
    term.loadAddon(new Unicode());
    term.unicode.activeVersion = '11';
    for (const id of UNHEARD) term.parser.registerOscHandler(id, () => true);
    this.strings = new Strings();
    this.unguard = guard(term);
    this.away = opened(term, $('termHost'));
    for (const [name, value] of Object.entries({ autocomplete: 'off', autocapitalize: 'none', autocorrect: 'off', spellcheck: 'false' })) term.textarea.setAttribute(name, value);
    term.textarea.setAttribute('aria-label', 'Terminal');
    term.attachCustomKeyEventHandler((e) => this.own(e));
    term.onData((text) => { if (this.term === term) this.typed(text); });
    term.onBinary((text) => { if (this.term === term) this.sent(Uint8Array.from(text, (c) => c.charCodeAt(0) & 0xff)); });
    this.fit();
    this.focus();
  }

  drop() {
    const { term } = this;
    this.term = null;
    this.unguard?.();
    term?.dispose();
    this.away?.();
    this.away = null;
  }

  /** Keys that are not the shell's: copy and paste, as terminals have them. */
  own(e) {
    if (!e.ctrlKey || !e.shiftKey || e.altKey || e.metaKey) return true;
    if (e.code === 'KeyV') return false; // (The browser pastes.)
    if (e.code !== 'KeyC') return true;
    e.preventDefault();
    if (e.type === 'keydown' && this.term.hasSelection()) navigator.clipboard?.writeText(this.term.getSelection()).catch(() => {});
    return false;
  }

  sized(font) {
    this.font = Math.max(FONTS[0], Math.min(FONTS[1], font));
    keep('term_font', String(this.font));
    if (this.term) this.term.options.fontSize = this.font;
    this.later();
  }

  later() {
    clearTimeout(this.fitting);
    this.fitting = setTimeout(() => this.fit(), RESIZE_PAUSE);
  }

  fit() {
    const { term } = this;
    const host = $('termHost');
    const cell = term?._core._renderService.dimensions.css.cell;
    if (!cell?.width || !cell.height || !host.clientWidth || !host.clientHeight) return;
    const size = fitting(host.clientWidth - SCROLLBAR, host.clientHeight, cell.width, cell.height);
    if (size.cols !== term.cols || size.rows !== term.rows) term.resize(size.cols, size.rows);
    this.shell.resize(size);
  }

  // ---- What is typed ----

  /** What xterm has for the shell: typed, pasted, or an answer of its own. */
  typed(text) {
    if (!this.shell.typing()) return;
    if (this.mods.size && [...text].length === 1) {
      text = modified(text, this.mods);
      this.mods.clear();
      this.marks();
    }
    this.sent(utf8(text));
  }

  sent(bytes, apart) {
    this.passed = this.shell.type(bytes, apart);
    if (!this.passed) this.say(t('Dài quá, hoặc máy kia nhận chưa kịp: chưa gửi phần vừa rồi.'));
  }

  press(key) {
    if (!this.term) return;
    const text = sequence(key, this.mods, this.term.modes.applicationCursorKeysMode);
    this.mods.clear();
    this.marks();
    this.term.input(text, true);
  }

  paste(text) {
    if (!this.term || !this.shell.typing()) { this.say(t('Terminal chưa mở: chưa gửi.')); return false; }
    this.mods.clear();
    this.marks();
    this.passed = true;
    this.term.paste(clean(text));
    return this.passed;
  }

  async fromClipboard() {
    const text = await navigator.clipboard?.readText?.().catch(() => null);
    if (typeof text === 'string') this.paste(text);
    else this.say(t('Trình duyệt không cho đọc bộ nhớ tạm. Bấm Soạn rồi dán vào đó.'));
  }

  compose(open) {
    $('termForm').hidden = !open;
    $('termCompose').setAttribute('aria-pressed', String(open));
    if (open) $('termText').focus();
    else this.focus();
  }

  /** A whole text at once, with Enter after it or without. */
  write(enter) {
    const text = $('termText').value;
    if (!this.paste(text)) return;
    // (Apart: programs that were just pasted to take it for a key, then.)
    if (enter) this.sent(utf8('\r'), true);
    $('termText').value = '';
    $('termText').focus();
  }

  /** Input methods that name no key (229): xterm looks at once what came of
   *  it, and what comes later, before the key is let go, it would lose. */
  keyboards() {
    const host = $('termHost');
    let late = false;
    let timer = null;
    const none = () => { clearTimeout(timer); late = false; };
    // (Bubbling: after xterm, whose look this one's follows.)
    this.on(host, 'keydown', (e) => { none(); if (e.keyCode === 229 && !e.isComposing) timer = setTimeout(() => { late = true; }); });
    for (const name of ['keyup', 'compositionstart', 'compositionend']) this.on(host, name, none, { capture: true });
    this.on(host, 'input', (e) => {
      if (!late || e.isComposing || !this.term) return;
      if (e.inputType === 'insertText' && e.data) this.term.input(e.data, true);
      else if (e.inputType === 'deleteContentBackward') this.term.input('\x7f', true);
    }, { capture: true });
  }

  // ---- Touch: a finger scrolls, as far as it moves ----

  touch() {
    const host = $('termHost');
    let y = null;
    let rest = 0;
    this.on(host, 'touchstart', (e) => { y = e.touches.length === 1 ? e.touches[0].clientY : null; rest = 0; }, { passive: true });
    this.on(host, 'touchmove', (e) => {
      const { term } = this;
      if (y === null || !term || e.touches.length !== 1) return;
      e.preventDefault();
      const at = e.touches[0];
      rest += y - at.clientY;
      y = at.clientY;
      const height = host.clientHeight / term.rows;
      const lines = Math.trunc(rest / height);
      if (!lines) return;
      rest -= lines * height;
      if (term.buffer.active.type === 'normal' && term.modes.mouseTrackingMode === 'none') { term.scrollLines(lines); return; }
      // A program that has the screen for itself: as a wheel turns there.
      for (let i = 0; i < Math.abs(lines); i++) {
        term.element.querySelector('.xterm-screen').dispatchEvent(new WheelEvent('wheel', { deltaY: Math.sign(lines), deltaMode: 1, clientX: at.clientX, clientY: at.clientY, bubbles: true, cancelable: true }));
      }
    }, { passive: false });
  }

  // ---- The session ----

  received(payload) {
    try { this.shell.received(payload); } catch (e) {
      // (Never the end of the picture.)
      console.error(e);
      this.shell.close();
      this.failed = true;
      this.look();
    }
  }
  connected() { this.shell.connected(); }
  lost() { this.shell.lost(); }

  /** The session is over. `own`: the person ended it here. What became of
   *  the shell, as `Shell.leave` says it. */
  end(own) {
    const told = own ? this.shell.leave() : '';
    if (!own) this.shell.lost();
    clearTimeout(this.fitting);
    clearTimeout(this.saying);
    this.watch.disconnect();
    this.drop();
    this.hide();
    $('term').style.top = $('term').style.height = $('term').style.bottom = '';
    return told;
  }
}
