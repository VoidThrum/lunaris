// The picture, sound and input of a session.
import * as input from './input.js';
import { t } from './text.js';

const $ = (id) => document.getElementById(id);
const signal = (type, payload) => JSON.stringify({ type, payload });
const HERE = 'this';

const setting = (name, otherwise) => { try { return localStorage.getItem(`lm_${name}`) ?? otherwise; } catch { return otherwise; } };
const keep = (name, value) => { try { localStorage.setItem(`lm_${name}`, value); } catch { /* private window */ } };

/** Frames a second this screen shows. */
const refreshRate = () => new Promise((done) => {
  let first = 0;
  let n = 0;
  const tick = (t) => {
    if (!first) first = t;
    if (++n > 20) done(Math.round((n - 1) * 1000 / Math.max(1, t - first)));
    else requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  setTimeout(() => done(60), 1500);
});

/** The codecs this browser decodes in hardware, best first; H.264 always. */
const codecs = async (size) => {
  const found = [];
  for (const [name, type] of [['h265', 'video/H265'], ['av1', 'video/AV1']]) {
    const known = RTCRtpReceiver.getCapabilities?.('video')?.codecs.some((c) => c.mimeType.toLowerCase() === type.toLowerCase());
    if (!known || !navigator.mediaCapabilities) continue;
    const can = await navigator.mediaCapabilities.decodingInfo({
      type: 'webrtc',
      video: { contentType: type, width: size.width, height: size.height, bitrate: size.bitrate * 1000, framerate: size.fps },
    }).catch(() => null);
    if (can?.supported && can.powerEfficient) found.push(name);
  }
  return [...found, 'h264'];
};

export class Viewer {
  /** `ended(reason)`: the session is over and will not come back by itself. */
  constructor(way, about, ended) {
    this.way = way;
    this.ended = ended;
    this.clipboard = about.clipboard === true;
    this.video = $('video');
    this.held = new input.Held();
    this.wheel = new input.Wheel();
    this.sequence = 0;
    this.channels = {};
    this.cursorSeq = 0;
    this.stop = new AbortController();
    this.quality = setting('quality', 'auto');
    this.display = setting('display', '');
    this.displays = [];
    this.zoom = { scale: 1, x: 0, y: 0 };
    this.listen();
    this.connect();
    this.hint();
  }

  // ---- Connection ----

  async connect() {
    this.status(t('Đang kết nối…'));
    const mine = {};
    this.line = mine;
    const current = () => this.line === mine && !this.stop.signal.aborted;
    try {
      const line = await this.way.connect((text) => { if (current()) this.message(JSON.parse(text)).catch((e) => this.unusable(e)); }, () => { if (current()) this.lost(); });
      if (!current()) { line.close(); return; }
      Object.assign(mine, line);
      this.send('GetCapabilities', { target_id: HERE });
    } catch { if (current()) this.lost(); }
  }

  /** What came could not be used (a codec this browser refuses, say). */
  unusable(e) {
    console.error(e);
    this.closePeer();
    this.send('EndSession', { target_id: HERE });
    this.status(t('Máy kia không lấy được hình. Thử Chất lượng khác hoặc kết nối lại.'));
  }

  /** The way to the computer is gone: back when there still is a session. */
  async lost() {
    this.line = null;
    this.closePeer();
    this.status(t('Mất kết nối, đang nối lại…'));
    const until = Date.now() + 60000;
    while (Date.now() < until && !this.stop.signal.aborted) {
      await new Promise((done) => setTimeout(done, 1000));
      const about = await this.way.resume().catch(() => undefined);
      if (this.stop.signal.aborted) return;
      if (about) { this.connect(); return; }
      if (about === null) break;
    }
    this.end(t('Phiên đã kết thúc.'));
  }

  send(type, payload) { this.line?.send?.(signal(type, payload)); }

  async message(m) {
    if (!m) return;
    const p = m.payload ?? {};
    if (m.type === 'CapabilitiesResponse') {
      this.displays = p.displays;
      this.hostOs = p.host_os;
      if (!this.displays.some((d) => d.id === this.display)) this.display = (this.displays.find((d) => d.is_primary) ?? this.displays[0])?.id ?? '';
      this.showDisplays();
      await this.request();
    } else if (m.type === 'Sdp') {
      await this.answer(p.sdp.sdp);
    } else if (m.type === 'IceCandidate') {
      const c = { candidate: p.candidate.candidate, sdpMid: p.candidate.sdp_mid, sdpMLineIndex: p.candidate.sdp_mline_index, usernameFragment: p.candidate.username_fragment };
      if (this.pc?.remoteDescription) this.pc.addIceCandidate(c).catch(() => {});
      else this.early.push(c);
    } else if (m.type === 'EncoderStatus') {
      this.picture = p.width && p.height ? { width: p.width, height: p.height } : null;
      this.encoder = p.encoder;
      this.fit();
    } else if (m.type === 'Failed') {
      this.closePeer();
      this.send('EndSession', { target_id: HERE });
      this.status(t('Máy kia không lấy được hình. Thử Chất lượng khác hoặc kết nối lại.'));
    } else if (m.type === 'EndSession') {
      this.end(t('Phiên đã chuyển sang cửa sổ khác hoặc bị ngắt ở máy kia.'));
    } else if (m.type === 'AccessRequest') {
      this.status(p.status === 'waiting' ? t('Chờ người ở máy kia cho phép…') : t('Người ở máy kia không cho phép.'));
    } else if (m.type === 'Error' && p.message === 'busy') {
      this.end(t('Thiết bị khác đang điều khiển máy này.'));
    } else if (m.type === 'Error' && p.message === 'too many') {
      this.end(t('Đang mở ở quá nhiều cửa sổ. Đóng bớt rồi thử lại.'));
    } else if (m.type === 'Error' && p.message === 'too fast') {
      clearTimeout(this.again);
      this.again = setTimeout(() => this.request(), 1100);
    }
  }

  /** Asks for the picture, with the display and quality chosen now. */
  async request() {
    this.closePeer();
    this.early = [];
    this.status(t('Đang lấy hình…'));
    this.refresh ??= await refreshRate();
    const display = this.displays.find((d) => d.id === this.display) ?? { width: 1920, height: 1080 };
    const size = input.wanted(this.quality, display, this.refresh);
    const decode = await codecs(size);
    this.started = performance.now();
    this.send('RequestSession', {
      ...size, codec: decode[0], display_id: this.display || null, decode_codecs: decode,
    });
  }

  async answer(sdp) {
    this.closePeer();
    const pc = new RTCPeerConnection();
    this.pc = pc;
    const stream = new MediaStream();
    this.video.srcObject = stream;
    pc.ontrack = (e) => {
      // Shown as it comes: no buffer that grows with every jitter.
      if ('jitterBufferTarget' in e.receiver) e.receiver.jitterBufferTarget = 0;
      if ('playoutDelayHint' in e.receiver) e.receiver.playoutDelayHint = 0;
      stream.addTrack(e.track);
      this.video.play().catch(() => {});
    };
    pc.ondatachannel = (e) => {
      const c = e.channel;
      c.binaryType = 'arraybuffer';
      this.channels[c.label] = c;
      if (c.label === 'cursor' || c.label === 'general') c.onmessage = (m) => this.cursor(m.data);
      if (c.label === 'clipboard' && this.clipboard) c.onmessage = (m) => this.copied(m.data);
    };
    pc.onicecandidate = (e) => {
      if (this.pc !== pc || !e.candidate) return;
      this.send('IceCandidate', { target_id: HERE, candidate: {
        candidate: e.candidate.candidate, sdp_mid: e.candidate.sdpMid,
        sdp_mline_index: e.candidate.sdpMLineIndex, username_fragment: e.candidate.usernameFragment ?? null,
      } });
    };
    pc.onconnectionstatechange = () => {
      if (this.pc !== pc) return;
      if (pc.connectionState === 'disconnected') { this.letGo(); this.status(t('Mạng chập chờn…')); }
      if (pc.connectionState === 'connected') this.status('');
      if (pc.connectionState === 'failed') this.request();
    };
    await pc.setRemoteDescription({ type: 'offer', sdp });
    for (const c of this.early.splice(0)) pc.addIceCandidate(c).catch(() => {});
    // The computer opens DTLS: it knows when its side is ready. Opened from
    // here the first packet comes too early there, and the next a second later.
    const answer = await pc.createAnswer();
    await pc.setLocalDescription({ type: 'answer', sdp: answer.sdp.replace(/a=setup:active/g, 'a=setup:passive') });
    if (this.pc !== pc) return;
    this.send('Sdp', { target_id: HERE, sdp: { ty: 'answer', sdp: pc.localDescription.sdp } });
    this.video.requestVideoFrameCallback?.(() => { this.firstFrame = Math.round(performance.now() - this.started); this.status(''); this.fit(); });
  }

  closePeer() {
    this.letGo();
    const pc = this.pc;
    this.pc = null;
    this.channels = {};
    this.cursorSeq = 0;
    pc?.close();
  }

  end(reason) {
    if (this.stop.signal.aborted) return;
    this.stop.abort();
    clearTimeout(this.again);
    this.closePeer();
    const line = this.line;
    this.line = null;
    line?.close?.();
    this.menu(false);
    this.zoom = { scale: 1, x: 0, y: 0 };
    this.place();
    this.video.srcObject = null;
    document.exitPointerLock?.();
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    this.ended(reason);
  }

  /** Numbers for measuring: what the browser counted so far. */
  async stats() {
    const out = { firstFrame: this.firstFrame, encoder: this.encoder, width: this.video.videoWidth, height: this.video.videoHeight };
    for (const r of (await this.pc?.getStats() ?? new Map()).values()) {
      if (r.type === 'inbound-rtp' && r.kind === 'video') Object.assign(out, { decoded: r.framesDecoded, dropped: r.framesDropped, lost: r.packetsLost, received: r.framesReceived, decoder: r.decoderImplementation, decodeMs: r.totalDecodeTime * 1000, jitterMs: r.jitterBufferDelay * 1000, emitted: r.jitterBufferEmittedCount, freezes: r.freezeCount, bytes: r.bytesReceived, at: r.timestamp });
      if (r.type === 'inbound-rtp' && r.kind === 'audio') out.audioPackets = r.packetsReceived;
      if (r.type === 'candidate-pair' && r.nominated) out.rttMs = r.currentRoundTripTime * 1000;
    }
    return out;
  }

  status(text) { $('state').textContent = text; }

  /** Cuts off the lines a decoder added below or beside the picture. */
  fit() {
    const decoded = { width: this.video.videoWidth, height: this.video.videoHeight };
    this.shown = input.shownSize(decoded, this.picture);
    const right = decoded.width - this.shown.width;
    const bottom = decoded.height - this.shown.height;
    this.video.style.objectViewBox = right || bottom ? `inset(0 ${right}px ${bottom}px 0)` : '';
  }

  // ---- Pointer of the computer ----

  cursor(text) {
    if (typeof text !== 'string') return;
    let c;
    try { c = JSON.parse(text); } catch { return; }
    if (c.type !== 'host_cursor') return;
    if (typeof c.seq === 'number') {
      if (c.seq < this.cursorSeq) return;
      this.cursorSeq = c.seq;
    }
    if (c.image) this.shape = this.drawn(c.image);
    const moving = this.hostOs === 'windows' && c.in_window_move_size && this.held.buttons.length > 0;
    const css = !c.visible || moving ? 'none' : this.shape ?? 'default';
    if (css !== this.css) { this.css = css; this.video.style.cursor = css; }
  }

  /** The computer's pointer as a CSS cursor: the system moves it, at once. */
  drawn(image) {
    const { width, height } = image;
    if (!(width > 0 && height > 0 && width <= 128 && height <= 128)) return 'default';
    const raw = Uint8ClampedArray.from(atob(image.rgba), (c) => c.charCodeAt(0));
    if (raw.length !== width * height * 4) return 'default';
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    canvas.getContext('2d').putImageData(new ImageData(raw, width, height), 0, 0);
    const at = (v, max) => Math.max(0, Math.min(max - 1, v | 0));
    return `url(${canvas.toDataURL()}) ${at(image.hotspot_x, width)} ${at(image.hotspot_y, height)}, default`;
  }

  // ---- Clipboard (only when it is on at the computer) ----

  copied(text) {
    let m;
    try { m = JSON.parse(text); } catch { return; }
    if (m.type !== 'clipboard' || typeof m.text !== 'string') return;
    this.lastClip = m.text;
    navigator.clipboard?.writeText(m.text).catch(() => {});
  }

  /** What was copied here goes over when the person pastes there. */
  async offerClipboard() {
    if (!this.clipboard) return;
    const text = await navigator.clipboard?.readText?.().catch(() => '') ?? '';
    const c = this.channels.clipboard;
    if (!text || text === this.lastClip || text.length > 1e6 || c?.readyState !== 'open') return;
    this.lastClip = text;
    c.send(JSON.stringify({ type: 'clipboard', text }));
    // It reaches the computer's clipboard before the key does.
    await new Promise((done) => setTimeout(done, 60));
  }

  // ---- Mouse, touch, keyboard ----

  out(channel, packet, droppable) {
    const c = this.channels[channel];
    // Positions that wait are old positions.
    if (c?.readyState === 'open' && !(droppable && c.bufferedAmount > 4096)) c.send(packet);
  }

  key(vk, down, modifiers = 0) {
    this.held.key(vk, down);
    this.out('keyboard', input.key(vk, down, modifiers));
  }

  /** `e`: where, sent on the same channel so that it comes first. */
  button(number, down, e) {
    this.held.button(number, down);
    const p = e && document.pointerLockElement !== this.video ? this.at(e) : null;
    if (p) this.out('mouse_reliable', this.position(p));
    this.out('mouse_reliable', input.button(number, down));
  }

  letGo() {
    this.pasting = null;
    const { keys, buttons } = this.held.release();
    for (const [vk, down] of keys) this.out('keyboard', input.key(vk, down, 0));
    for (const b of buttons) this.out('mouse_reliable', input.button(b, false));
  }

  at(e) {
    const size = this.shown ?? { width: this.video.videoWidth, height: this.video.videoHeight };
    if (!size.width) return null;
    return input.onPicture(e.clientX, e.clientY, this.video.getBoundingClientRect(), size.width, size.height);
  }

  position(p) {
    const display = this.displays.find((d) => d.id === this.display);
    const size = display?.width > 0 && display.height > 0 ? display : { width: this.video.videoWidth, height: this.video.videoHeight };
    return input.absolute(p[0], p[1], ++this.sequence, size);
  }

  move(e) {
    const p = this.at(e);
    if (p) this.out('mouse_absolute', this.position(p), true);
  }

  listen() {
    const signal = this.stop.signal;
    const v = this.video;
    const on = (target, name, handler, options = {}) => target.addEventListener(name, handler, { signal, ...options });
    const locked = () => document.pointerLockElement === v;

    // Unmerged moves where there are any: every one counts with a locked pointer.
    const moved = (e) => {
      if (e.pointerType === 'touch') return;
      if (locked()) {
        let dx = 0;
        let dy = 0;
        for (const c of e.getCoalescedEvents?.() ?? []) { dx += c.movementX; dy += c.movementY; }
        if (!dx && !dy) { dx = e.movementX; dy = e.movementY; }
        if (dx || dy) this.out('mouse_relative', input.relative(dx, dy));
      } else {
        this.move(e);
      }
    };
    const raw = 'onpointerrawupdate' in v && window.isSecureContext;
    on(v, raw ? 'pointerrawupdate' : 'pointermove', moved);
    on(v, 'pointerdown', (e) => {
      if (e.pointerType === 'touch') return;
      // (Not prevented: that would also keep the mousedown below from coming.)
      v.focus();
      if (!locked()) { v.setPointerCapture(e.pointerId); this.move(e); }
    });
    // Buttons from mouse events: each press has one, also the second of two.
    on(v, 'mousedown', (e) => { e.preventDefault(); if (input.BUTTONS[e.button]) this.button(input.BUTTONS[e.button], true, e); });
    on(window, 'mouseup', (e) => {
      const b = input.BUTTONS[e.button];
      if (b && this.held.buttons.includes(b)) { e.preventDefault(); this.button(b, false, e); }
    });
    on(v, 'contextmenu', (e) => e.preventDefault());
    on(v, 'auxclick', (e) => e.preventDefault());
    on(v, 'wheel', (e) => {
      e.preventDefault();
      const n = this.wheel.take(e.deltaX, e.deltaY, e.deltaMode);
      if (!n) return;
      const p = locked() ? null : this.at(e);
      if (p) this.out('mouse_reliable', this.position(p));
      this.out('mouse_reliable', input.wheel(n[0], n[1]));
    }, { passive: false });

    // Touch: tap clicks, a long press is the right button, a drag drags, two
    // fingers scroll, or zoom when they move apart.
    const between = (e) => Math.hypot(e.touches[0].clientX - e.touches[1].clientX, e.touches[0].clientY - e.touches[1].clientY);
    let touch = null;
    on(v, 'touchstart', (e) => {
      e.preventDefault();
      clearTimeout(touch?.timer);
      if (e.touches.length === 2) {
        if (touch?.down) this.button(1, false);
        touch = { two: true, x: e.touches[0].clientX, y: e.touches[0].clientY, apart: between(e) };
      } else if (e.touches.length === 1) {
        const t = e.touches[0];
        const mine = { clientX: t.clientX, clientY: t.clientY, x: t.clientX, y: t.clientY };
        mine.timer = setTimeout(() => { mine.right = true; this.button(3, true, mine); this.button(3, false); }, 500);
        touch = mine;
      }
    }, { passive: false });
    on(v, 'touchmove', (e) => {
      e.preventDefault();
      const t = e.touches[0];
      if (!touch) return;
      if (touch.two && e.touches.length > 1) {
        const apart = between(e);
        const x = (e.touches[0].clientX + e.touches[1].clientX) / 2;
        const y = (e.touches[0].clientY + e.touches[1].clientY) / 2;
        if (!touch.pinch && Math.abs(apart - touch.apart) > 40) Object.assign(touch, { pinch: true, apart, mx: x, my: y });
        if (touch.pinch) {
          this.zoom = input.pinched(this.zoom, apart / touch.apart, x, y, x - touch.mx, y - touch.my, v.offsetWidth, v.offsetHeight);
          Object.assign(touch, { apart, mx: x, my: y });
          this.place();
          return;
        }
        const n = this.wheel.take(touch.x - t.clientX, touch.y - t.clientY, 0);
        touch.x = t.clientX;
        touch.y = t.clientY;
        if (n) this.out('mouse_reliable', input.wheel(n[0], n[1]));
      } else if (!touch.two && !touch.right) {
        if (!touch.down && Math.hypot(t.clientX - touch.x, t.clientY - touch.y) > 10) {
          clearTimeout(touch.timer);
          touch.down = true;
          this.button(1, true, touch);
        }
        if (touch.down) this.move(t);
      }
    }, { passive: false });
    const lifted = (e) => {
      e.preventDefault();
      clearTimeout(touch?.timer);
      if (touch && !touch.two && !touch.right) {
        if (!touch.down && e.type === 'touchend') this.button(1, true, touch);
        if (this.held.buttons.includes(1)) this.button(1, false);
      }
      if (!e.touches.length) touch = null;
    };
    on(v, 'touchend', lifted, { passive: false });
    on(v, 'touchcancel', lifted, { passive: false });

    const mac = /Mac/.test(navigator.platform);
    const typed = (e, down) => {
      if (document.activeElement !== v && document.activeElement !== document.body) return;
      const vk = input.KEY_TO_VK[e.code];
      if (!vk) return;
      e.preventDefault();
      const m = input.modifiersOf(e);
      // While what was copied here goes over, keys wait in order: Ctrl let go
      // quickly must not overtake the V it belongs to.
      if (this.pasting) { this.pasting.push([vk, down, m]); return; }
      if (!down && !this.held.keys.includes(vk)) return;
      if (this.clipboard && down && e.code === 'KeyV' && (e.ctrlKey || e.metaKey)) {
        const waiting = [[vk, true, m]];
        if (mac && e.metaKey) waiting.push([vk, false, m]);
        this.pasting = waiting;
        // (A browser that asks whether it may read it answers late or never.)
        const late = new Promise((done) => setTimeout(done, 2000));
        Promise.race([this.offerClipboard().catch(() => {}), late]).then(() => {
          // (Everything was let go meanwhile: nothing is pressed any more.)
          if (this.pasting !== waiting) return;
          this.pasting = null;
          for (const k of waiting) this.key(...k);
        });
        return;
      }
      this.key(vk, down, m);
      // macOS says nothing of keys let go while Command is held.
      if (down && mac && e.metaKey && !e.code.startsWith('Meta')) this.key(vk, false, m);
    };
    on(window, 'keydown', (e) => typed(e, true), { capture: true });
    on(window, 'keyup', (e) => typed(e, false), { capture: true });
    on(window, 'blur', () => this.letGo());
    on(document, 'visibilitychange', () => { if (document.hidden) this.letGo(); });
    on(window, 'pagehide', () => this.letGo());
    on(document, 'pointerlockchange', () => { if (!locked()) this.letGo(); });
    on(v, 'resize', () => this.fit());

    // ---- Keyboard of a phone ----
    const typing = $('typing');
    on($('keys'), 'click', () => {
      if (document.activeElement === typing) { v.focus(); return; }
      typing.value = input.BLANK;
      typing.focus();
      typing.setSelectionRange(1, 1);
    });
    // (Or the button would take the focus, and the keyboard go, before the click.)
    for (const id of ['keys', 'menuButton', 'full']) on($(id), 'pointerdown', (e) => e.preventDefault());
    let before = input.BLANK;
    on(typing, 'focus', () => { before = input.BLANK; });
    on(typing, 'input', (e) => {
      const { erase, text } = input.typed(before, typing.value);
      before = typing.value;
      for (let i = 0; i < erase; i++) { this.key(8, true); this.key(8, false); }
      for (const part of text.split(/(\n)/)) {
        if (part === '\n') { this.key(13, true); this.key(13, false); } else for (const piece of input.pieces(part)) this.out('keyboard', input.text(piece));
      }
      // Never empty (an empty one says nothing of Backspace), never long.
      if (!e.isComposing && (!typing.value.startsWith(input.BLANK) || typing.value.length > 200)) {
        typing.value = input.BLANK;
        before = input.BLANK;
      }
    });

    // ---- Toolbar ----
    const bar = $('bar');
    on($('menuButton'), 'click', () => this.menu($('menu').hidden));
    on(v, 'pointerdown', () => this.menu(false));
    // Held by the name it goes aside: it must not cover what is needed there.
    on($('name'), 'pointerdown', (e) => {
      const from = e.clientX - (bar.offsetLeft - bar.offsetWidth / 2);
      $('name').setPointerCapture(e.pointerId);
      const drag = (m) => {
        const half = bar.offsetWidth / 2;
        bar.style.left = `${Math.max(half, Math.min($('session').offsetWidth - half, m.clientX - from + half))}px`;
      };
      $('name').onpointermove = drag;
      $('name').onpointerup = () => { $('name').onpointermove = null; };
    });
    on($('full'), 'click', async () => {
      if (document.fullscreenElement) { await document.exitFullscreen(); return; }
      await $('session').requestFullscreen?.().catch(() => {});
      // The browser's own shortcuts (Alt+Tab, Ctrl+W) go to the computer.
      navigator.keyboard?.lock?.().catch(() => {});
      v.focus();
    });
    on($('lock'), 'click', () => {
      this.menu(false);
      v.focus();
      this.tell(t('Nhấn Esc để thả chuột.'));
      Promise.resolve(v.requestPointerLock({ unadjustedMovement: true })).catch(() => v.requestPointerLock());
    });
    const sound = () => { $('sound').setAttribute('aria-pressed', String(!v.muted)); };
    on($('sound'), 'click', () => { v.muted = !v.muted; sound(); v.focus(); });
    // Browsers play sound only after the person did something here.
    v.muted = true;
    on(v, 'mousedown', () => { v.muted = false; sound(); }, { once: true });
    sound();
    on($('cad'), 'click', () => {
      for (const vk of [0xA2, 0xA4, 0x2E]) this.key(vk, true);
      for (const vk of [0x2E, 0xA4, 0xA2]) this.key(vk, false);
      v.focus();
    });
    $('quality').value = this.quality;
    on($('quality'), 'change', (e) => { this.quality = e.target.value; keep('quality', this.quality); v.focus(); this.request(); });
    on($('display'), 'change', (e) => { this.display = e.target.value; keep('display', this.display); v.focus(); this.request(); });
    on($('leave'), 'click', () => this.end(t('Đã ngắt.')));
  }

  showDisplays() {
    $('display').replaceChildren(...this.displays.map((d, i) => new Option(t('Màn hình {0} ({1}×{2})', i + 1, d.width, d.height), d.id, false, d.id === this.display)));
    $('displayRow').hidden = this.displays.length < 2;
  }

  menu(open) {
    $('menu').hidden = !open;
    if (open) $('hint').hidden = true;
    $('bar').classList.toggle('open', open);
    $('menuButton').setAttribute('aria-expanded', String(open));
  }

  /** Where the zoomed picture is. */
  place() {
    const { scale, x, y } = this.zoom;
    this.video.style.transform = scale === 1 ? '' : `translate(${x}px, ${y}px) scale(${scale})`;
  }

  tell(text) {
    clearTimeout(this.telling);
    $('hint').textContent = text;
    $('hint').hidden = false;
    this.telling = setTimeout(() => { $('hint').hidden = true; }, 6000);
  }

  /** How this is used, the first time. */
  hint() {
    const touch = matchMedia('(any-pointer: coarse)').matches && !matchMedia('(any-pointer: fine)').matches;
    const name = touch ? 'hint_touch' : 'hint_mouse';
    if (setting(name, '')) return;
    keep(name, '1');
    this.tell(touch ? t('Chạm: bấm. Giữ: chuột phải. Hai ngón: cuộn, chụm để phóng to.') : t('Bấm ☰ để đổi chất lượng, tiếng, bàn phím. Bấm ✕ để ngắt.'));
  }
}
