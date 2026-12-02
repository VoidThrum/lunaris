// Sends a file to the computer, when the person there says yes. One at a time.
import { t } from './text.js';

/** As the computer takes it (files.rs). */
export const MOST = 50 * 1024 * 1024;
const WINDOW = 12;

const base64 = (bytes) => {
  let text = '';
  for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(text);
};
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, '0')).join('');

/** One file on its way. `send(fields)` sends a message; `changed()` is called
 *  whenever `state` or `share` is another: 'asking', 'sending', 'done', 'over'. */
export class Sending {
  constructor(file, send, changed) {
    Object.assign(this, { file, send, changed, state: 'asking', why: '', share: 0, sent: 0, written: 0 });
    if (file.size > MOST) this.over('big');
    else send({ action: 'offer', name: file.name, n: file.size });
  }

  get running() { return this.state === 'asking' || this.state === 'sending'; }

  over(why) {
    if (!this.running) return;
    this.state = 'over';
    this.why = why;
    this.bytes = null;
    this.changed();
  }

  cancel() {
    if (!this.running) return;
    this.send({ action: 'cancel' });
    this.over('cancelled');
  }

  async received({ action, status, name, n }) {
    if (!this.running) return;
    if (action === 'go' && this.state === 'asking' && n > 0) {
      this.state = 'sending';
      this.name = name;
      this.part = Math.min(n, 32768);
      this.changed();
      try {
        const bytes = new Uint8Array(await this.file.arrayBuffer());
        if (bytes.length !== this.file.size) throw new Error('changed');
        this.hash = hex(await crypto.subtle.digest('SHA-256', bytes));
        this.bytes = bytes;
      } catch { this.send({ action: 'cancel' }); this.over('unreadable'); }
      this.more();
    } else if (action === 'ack' && this.state === 'sending') {
      this.written = Math.max(this.written, Math.min(n, this.sent));
      this.share = this.file.size ? this.written / this.file.size : 1;
      this.more();
      this.changed();
    } else if (action === 'done' && this.state === 'sending' && this.ended) {
      this.state = 'done';
      this.name = name;
      this.bytes = null;
      this.changed();
    } else if (action === 'refused' || action === 'failed') {
      this.over(status);
    }
  }

  more() {
    if (this.state !== 'sending' || !this.bytes || this.ended) return;
    while (this.sent < this.bytes.length && this.sent - this.written < WINDOW * this.part) {
      const part = this.bytes.subarray(this.sent, this.sent + this.part);
      this.sent += part.length;
      this.send({ action: 'data', data: base64(part) });
    }
    if (this.sent === this.bytes.length) {
      this.ended = true;
      this.send({ action: 'end', data: this.hash });
    }
  }
}

/** Where it stands, for a person. */
export const told = (s) => {
  const name = s.name || s.file.name;
  if (s.state === 'asking') return t('Chờ người ở máy kia nhận “{0}”…', name);
  if (s.state === 'sending') return t('Đang gửi “{0}”: {1}%', name, Math.floor(s.share * 100));
  if (s.state === 'done') return t('Đã gửi. Ở máy kia: Downloads/PhoLink/{0}', name);
  const words = {
    big: () => t('File lớn quá. Gửi được tối đa 50 MB mỗi file.'),
    off: () => t('Máy kia chưa cho thiết bị này gửi file.'),
    denied: () => t('Người ở máy kia không nhận file này.'),
    timeout: () => t('Không ai ở máy kia trả lời.'),
    unattended: () => t('Không ai ở máy kia trả lời.'),
    many: () => t('Máy kia đã nhận đủ 20 file trong một giờ. Thử lại sau.'),
    full: () => t('Ổ đĩa máy kia gần đầy.'),
    folder: () => t('Máy kia không ghi được vào Downloads/PhoLink.'),
    name: () => t('Tên file này không dùng được.'),
    unreadable: () => t('Không đọc được file này.'),
    cancelled: () => t('Đã hủy gửi file.'),
    busy: () => t('Chưa gửi được: máy kia đang bận hoặc bạn không còn điều khiển.'),
  };
  return Object.hasOwn(words, s.why) ? words[s.why]() : t('Gửi file bị ngắt giữa chừng. File chưa được lưu ở máy kia.');
};

const $ = (id) => document.getElementById(id);

export class Files {
  /** `offered`: whether this device may (undefined: an older computer). */
  constructor(viewer, on, offered) {
    this.viewer = viewer;
    this.now = null;
    $('sendFile').hidden = offered !== true;
    $('sheetFile').hidden = offered !== true;
    $('sending').hidden = true;
    const pick = () => { viewer.menu(false); viewer.phone?.sheet(false); $('file').value = ''; $('file').click(); };
    on($('sendFile'), 'click', pick);
    on($('sheetFile'), 'click', pick);
    on($('file'), 'change', () => { const f = $('file').files[0]; if (f) this.start(f); });
    on($('sendingStop'), 'click', () => { if (this.now?.running) this.now.cancel(); else this.close(); });
  }

  start(file) {
    if (this.now?.running) return;
    this.now = new Sending(file, (fields) => this.viewer.send('File', { target_id: 'this', ...fields }), () => this.show());
    this.show();
  }

  show() {
    if (!this.now) return;
    $('sending').hidden = false;
    $('sendingText').textContent = told(this.now);
    $('sendingShare').hidden = this.now.state !== 'sending';
    $('sendingShare').value = this.now.share;
    $('sendingStop').textContent = this.now.running ? t('Hủy') : t('Đóng');
  }

  close() { this.now = null; $('sending').hidden = true; this.viewer.video.focus(); }
  received(p) { this.now?.received(p); }
  /** The connection is gone: so is what was on its way. */
  lost() { this.now?.over('gone'); }
}
