// The menu "Send keys", and what is said over a picture that is dark or not
// there.
import * as input from './input.js';
import * as keys from './sendkeys.js';
import { t } from './text.js';
import { TRIES, Wake, Watch, black } from './wake.js';

const $ = (id) => document.getElementById(id);
const setting = (name, otherwise) => { try { return localStorage.getItem(`lm_${name}`) ?? otherwise; } catch { return otherwise; } };
const keep = (name, value) => { try { localStorage.setItem(`lm_${name}`, value); } catch { /* private window */ } };

/** (Not in step with a cursor that blinks once a second.) */
const LOOK = 730;
/** No picture for so long: something is offered. */
const LATE = 6000;
const SURE = 4000;
const AGAIN = 2000;
const SAMPLE = [160, 90];

const TITLES = {
  common: () => t('Hay dùng'),
  windows: () => t('Cửa sổ'),
  edit: () => t('Soạn thảo'),
  linux: () => 'Linux',
  functions: () => t('Phím chức năng'),
  others: () => t('Phím khác'),
  sound: () => t('Âm lượng'),
};
const SPOKEN = { '←': () => t('Mũi tên trái'), '↑': () => t('Mũi tên lên'), '→': () => t('Mũi tên phải'), '↓': () => t('Mũi tên xuống'), Menu: () => t('Phím menu chuột phải'), Mute: () => t('Tắt tiếng'), 'Vol −': () => t('Giảm âm lượng'), 'Vol +': () => t('Tăng âm lượng') };
const SHOWN = { Delete: 'Del', 'Print Screen': 'PrtSc', Mute: () => t('Tắt tiếng'), 'Vol −': () => t('Nhỏ hơn'), 'Vol +': () => t('To hơn') };
const shown = (c) => {
  const text = SHOWN[keys.label(c)];
  return typeof text === 'function' ? text() : text ?? keys.label(c).replace('+Delete', '+Del');
};

const button = (text, work, on) => {
  const b = document.createElement('button');
  b.type = 'button';
  b.textContent = text;
  on(b, 'click', work);
  return b;
};

export class KeysMenu {
  /** `lights`: this computer lights its screen when asked (`about.wake`). */
  constructor(viewer, on, lights) {
    this.viewer = viewer;
    this.on = on;
    this.lights = lights;
    this.watch = new Watch();
    this.own = keys.readOwn(setting('keys', '[]'));
    this.away = false;
    const canvas = document.createElement('canvas');
    [canvas.width, canvas.height] = SAMPLE;
    this.canvas = canvas.getContext('2d', { willReadFrequently: true });
    this.wake = new Wake({ nudge: () => this.nudge(), again: (n) => viewer.anew(n), look: () => this.seen(), changed: () => this.waking() });
    this.wire();
    this.open(false);
    this.offer();
    this.timer = setInterval(() => this.look(), LOOK);
  }

  wire() {
    const { on } = this;
    on($('keysButton'), 'click', () => this.open(!this.shown));
    on($('menuKeys'), 'click', () => this.open(true));
    on($('sheetSend'), 'click', () => { this.viewer.phone.sheet(false); this.open(true); });
    on($('sendClose'), 'click', () => this.open(false));
    // (Anywhere: a press on its heading leaves the focus nowhere.)
    on(document, 'keydown', (e) => { if (this.shown) this.keydown(e); });
    on($('send'), 'click', (e) => { if (e.target === $('send')) this.open(false); });
    on($('sendWake'), 'click', () => this.light());
    on($('sendAgain'), 'click', () => this.reconnect());
    on($('offerWake'), 'click', () => this.light());
    on($('offerAgain'), 'click', () => this.reconnect());
    on($('offerClose'), 'click', () => this.dismiss());
    $('sendType').placeholder = t('Gõ một phím');
    this.builder();
  }

  // ---- The menu ----

  open(open) {
    const was = this.shown;
    this.shown = open;
    $('send').hidden = !open;
    $('keysButton').setAttribute('aria-expanded', String(open));
    this.unsure();
    if (open) {
      this.viewer.menu(false);
      this.viewer.chat.open(false);
      this.viewer.phone.closeKeyboard();
      this.viewer.letGo();
      this.fill();
      this.say('');
      $('sendScroll').scrollTop = 0;
      $('sendWake').focus({ preventScroll: true });
    } else {
      this.mods?.clear();
      this.marks();
      if (was && !this.viewer.stop.signal.aborted) this.viewer.video.focus();
    }
  }

  keydown(e) {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); this.open(false); return; }
    if (e.key !== 'Tab') return;
    // (Around: the picture behind it would take the keys.)
    const all = [...$('sendCard').querySelectorAll('button, select, input')].filter((x) => !x.disabled && x.offsetParent);
    const at = all.indexOf(document.activeElement);
    const next = e.shiftKey ? (at <= 0 ? all.at(-1) : null) : (at === all.length - 1 ? all[0] : null);
    if (next) { e.preventDefault(); next.focus(); }
  }

  key(c) {
    const b = button(shown(c), () => this.press(c, b), this.on);
    const name = keys.label(c);
    if (SPOKEN[name]) { b.setAttribute('aria-label', SPOKEN[name]()); b.title = SPOKEN[name](); }
    return b;
  }

  fill() {
    const os = this.viewer.hostOs;
    if (this.filled !== `${os}`) {
      this.filled = `${os}`;
      $('sendGroups').replaceChildren(...keys.groups(os).map(([id, all]) => {
        const group = document.createElement('section');
        const title = document.createElement('h3');
        title.textContent = TITLES[id]();
        const row = document.createElement('div');
        row.className = 'keys';
        row.append(...all.map((c) => this.key(c)));
        group.append(title, row);
        return group;
      }));
      $('sendSas').hidden = os !== 'windows';
    }
    this.mine();
  }

  say(text) { $('sendNote').textContent = text; }

  /** What closes or locks takes a second press of the same button. */
  press(c, b) {
    if (keys.risky(c) && this.sure !== b) {
      this.unsure();
      this.sure = b;
      b.classList.add('sure');
      this.say(t('Bấm lần nữa để gửi {0}.', keys.label(c)));
      this.doubt = setTimeout(() => { this.unsure(); this.say(''); }, SURE);
      return;
    }
    this.unsure();
    this.send(c);
  }

  unsure() {
    clearTimeout(this.doubt);
    this.sure?.classList.remove('sure');
    this.sure = null;
  }

  /** All of it at once, so that nothing comes in between and nothing stays
   *  down when the session ends. */
  async send(c) {
    const { viewer } = this;
    if (!viewer.canPress()) { this.say(t('Chưa gửi: chưa có kết nối điều khiển.')); return; }
    viewer.letGo();
    if (keys.label(c) === 'Ctrl+V') {
      await Promise.race([viewer.offerClipboard().catch(() => {}), new Promise((late) => setTimeout(late, 2000))]);
      if (!viewer.canPress()) return;
    }
    for (const stroke of keys.strokes(c)) viewer.key(...stroke);
    this.say(t('Đã gửi {0}.', keys.label(c)));
  }

  // ---- The one put together here ----

  builder() {
    const { on } = this;
    this.mods = new Set();
    $('sendMods').replaceChildren(...Object.entries(keys.MODIFIERS).map(([id, [, , name]]) => {
      const b = button(name, () => { if (!this.mods.delete(id)) this.mods.add(id); this.marks(); }, on);
      b.dataset.modifier = id;
      return b;
    }));
    $('sendKey').replaceChildren(...[...keys.KEYS].map(([name, vk]) => new Option(SHOWN[name] instanceof Function ? SHOWN[name]() : name, String(vk))));
    const pick = (vk) => { if (keys.isKey(vk)) { this.unsure(); $('sendKey').value = String(vk); return true; } return false; };
    on($('sendType'), 'keydown', (e) => {
      // (Tab goes on, Escape closes. A phone's keyboard names no keys.)
      if (['Tab', 'Escape', 'Unidentified'].includes(e.key) || e.isComposing) return;
      const vk = input.KEY_TO_VK[e.code];
      if (vk && pick(vk)) { e.preventDefault(); e.stopPropagation(); }
    });
    on($('sendType'), 'input', () => {
      const vk = keys.ofCharacter([...$('sendType').value].at(-1) ?? '');
      if (vk !== null) pick(vk);
      $('sendType').value = '';
    });
    const made = () => keys.combo([...this.mods], Number($('sendKey').value));
    const go = button(t('Gửi'), () => this.press(made(), go), on);
    go.id = 'sendGo';
    const save = button(t('Lưu'), () => {
      const own = keys.withOwn(this.own, made());
      if (!own) { this.say(t('Đã đủ {0} tổ hợp. Xóa bớt rồi lưu.', keys.OWN)); return; }
      this.kept(own);
      this.say(t('Đã lưu {0}.', keys.label(made())));
    }, on);
    $('sendBuild').replaceChildren(go, save);
    for (const id of ['sendKey', 'sendMods']) on($(id), id === 'sendKey' ? 'change' : 'click', () => this.unsure());
    this.marks();
  }

  marks() {
    for (const b of $('sendMods').children) b.setAttribute('aria-pressed', String(!!this.mods?.has(b.dataset.modifier)));
  }

  kept(own) {
    this.own = own;
    keep('keys', JSON.stringify(own));
    this.mine();
  }

  mine() {
    $('sendOwnPart').hidden = !this.own.length;
    $('sendOwn').replaceChildren(...this.own.map((c) => {
      const both = document.createElement('span');
      const drop = button('✕', () => { this.kept(keys.withoutOwn(this.own, c)); $('sendKey').focus(); }, this.on);
      drop.setAttribute('aria-label', t('Xóa {0}', keys.label(c)));
      both.append(this.key(c), drop);
      return both;
    }));
  }

  // ---- The picture ----

  /** A few of the picture's pixels; null when there is none. */
  pixels() {
    const { viewer } = this;
    if (!viewer.fresh || !viewer.video.videoWidth) return null;
    try {
      this.canvas.drawImage(viewer.video, 0, 0, ...SAMPLE);
      return this.canvas.getImageData(0, 0, ...SAMPLE).data;
    } catch { return null; }
  }

  seen() {
    const pixels = this.pixels();
    return !pixels ? 'none' : black(pixels) ? 'black' : 'picture';
  }

  nudge() {
    const { viewer } = this;
    if (viewer.canPress()) {
      viewer.letGo();
      viewer.key(0xA0, true, 1);
      viewer.key(0xA0, false, 0);
      viewer.stir();
    }
    this.woken = undefined;
    if (this.lights) viewer.send('Wake', { target_id: 'this' });
  }

  /** The computer's word on it. */
  answered(p) { if (typeof p.ok === 'boolean') this.woken = p.ok; }

  /** The screen lit, and the picture anew. */
  light() {
    this.away = false;
    this.unsure();
    if (this.viewer.asked) { this.say(t('Đợi người ở máy kia cho phép đã.')); return; }
    this.open(false);
    if (this.viewer.terminal.shown) return;
    this.wake.start();
  }

  reconnect() {
    this.wake.stop();
    this.away = false;
    // (Pressed twice it is still one.)
    if (performance.now() - (this.reconnected ?? -AGAIN) < AGAIN) return;
    this.reconnected = performance.now();
    this.open(false);
    this.offer();
    this.viewer.reconnect();
  }

  dismiss() {
    this.wake.stop();
    this.watch.dismiss();
    this.black = false;
    this.away = true;
    this.offer();
    this.viewer.video.focus();
  }

  waking() {
    if (this.wake.state === 'done') this.viewer.tell(t('Đã có hình.'));
    this.offer();
  }

  look() {
    if (document.hidden || this.viewer.terminal.shown) return;
    const pixels = this.pixels();
    this.black = this.watch.look(pixels, performance.now());
    if (pixels) this.away = false;
    this.offer();
  }

  /** What is said over the picture, if anything. */
  offer() {
    const { wake, viewer } = this;
    const running = wake.running();
    const failed = wake.state === 'dark' || wake.state === 'none';
    const none = !viewer.fresh && !viewer.asked && viewer.ready() && (viewer.failed || performance.now() - (viewer.started ?? Infinity) > LATE) && !this.away;
    const open = !this.shown && !viewer.terminal?.shown && (running || failed || none || !!this.black);
    const note = wake.state === 'waking' ? t('Đang làm sáng màn hình, lần {0}/{1}…', wake.n, TRIES)
      : wake.state === 'fetching' ? t('Đang lấy lại hình, lần {0}/{1}…', wake.n, TRIES)
        : wake.state === 'dark' ? `${t('Có hình nhưng vẫn đen. Thử bấm một phím, hoặc F5 để tải lại trang. Nếu máy đang khóa, có thể phải gõ mật khẩu của máy đó.')}${this.woken === false ? ` ${t('Máy kia báo không bật được màn hình.')}` : ''}`
          : wake.state === 'none' ? t('Vẫn chưa có hình. Thử F5 để tải lại trang. Nếu máy kia đang ngủ, PhoLink không đánh thức được: phải bật ở máy đó.')
            : none ? t('Chưa có hình. Có thể màn hình máy kia đang tắt.') : t('Màn hình đang đen. Có thể máy kia đã tắt màn hình.');
    if (open) {
      if ($('offerText').textContent !== note) $('offerText').textContent = note;
      $('offer').classList.toggle('busy', running);
      $('offerWake').hidden = running;
      $('offerWake').textContent = failed ? t('Thử lại') : t('Làm sáng màn hình');
      $('offerAgain').hidden = !failed;
    }
    $('offer').hidden = !open;
    $('session').classList.toggle('offering', open);
  }

  /** Somebody there is asked whether this may be: they are not asked again. */
  asked() {
    this.wake.stop();
    this.offer();
  }

  /** The terminal opens over it. */
  under() {
    this.wake.stop();
    this.open(false);
    this.offer();
  }

  end() {
    clearInterval(this.timer);
    this.wake.stop();
    this.open(false);
    this.offer();
    $('offer').hidden = true;
  }
}
