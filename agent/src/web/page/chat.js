// The chat with the person at the computer.
import { t } from './text.js';

const $ = (id) => document.getElementById(id);
/** As the agent takes it (chat.rs), in bytes. */
export const MAX_TEXT = 4000;
export const fits = (text) => new TextEncoder().encode(text.trim()).length <= MAX_TEXT;

let count = 0;

export class Chat {
  /** `offered`: the computer has a chat. */
  constructor(viewer, on, offered) {
    this.viewer = viewer;
    this.unread = 0;
    this.mine = new Map();
    for (const id of ['chatButton', 'phoneChat']) {
      $(id).hidden = !offered;
      on($(id), 'click', () => this.open($('chat').hidden));
    }
    $('chatLines').replaceChildren();
    $('chatEmpty').hidden = false;
    $('chatText').value = '';
    this.note('');
    this.open(false);
    on($('chatClose'), 'click', () => this.open(false));
    on($('chatForm'), 'submit', (e) => { e.preventDefault(); this.write(); });
    on($('chatText'), 'keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); this.write(); }
      if (e.key === 'Escape') this.open(false);
    });
  }

  note(text) { $('chatNote').textContent = text; }

  badge() {
    for (const e of document.querySelectorAll('.unread')) { e.textContent = this.unread ? String(Math.min(this.unread, 99)) : ''; e.hidden = !this.unread; }
  }

  open(open) {
    $('chat').hidden = !open;
    if (open) {
      this.unread = 0;
      this.viewer.menu(false);
      $('chatLines').scrollTop = $('chatLines').scrollHeight;
      $('chatText').focus();
    } else if ($('chat').contains(document.activeElement)) this.viewer.video.focus();
    this.badge();
  }

  add(text, mine) {
    $('chatEmpty').hidden = true;
    const line = document.createElement('li');
    line.className = mine ? 'mine' : '';
    const said = document.createElement('p');
    // (Text, never markup: it comes from another computer.)
    said.textContent = text;
    const about = document.createElement('small');
    about.textContent = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    line.append(said, about);
    $('chatLines').append(line);
    while ($('chatLines').children.length > 300) $('chatLines').firstChild.remove();
    $('chatLines').scrollTop = $('chatLines').scrollHeight;
    return line;
  }

  write() {
    const text = $('chatText').value.trim();
    if (!text) return;
    if (!fits(text)) { this.note(t('Tin nhắn dài quá.')); return; }
    const id = `${Date.now().toString(36)}-${(++count).toString(36)}`;
    if (!this.viewer.ready()) { this.note(t('Đang mất kết nối: chưa gửi.')); return; }
    this.viewer.send('Chat', { target_id: 'this', id, text });
    this.mine.set(id, this.add(text, true));
    $('chatText').value = '';
    this.note('');
  }

  /** What became of a line written here: "shown", "unattended" or "refused". */
  sent({ id, status }) {
    const line = this.mine.get(id);
    this.mine.delete(id);
    if (!line) return;
    if (status === 'refused') { line.classList.add('failed'); this.note(t('Chưa gửi được: gửi nhanh quá, hoặc tin nhắn dài quá.')); }
    if (status === 'unattended') this.note(t('Đã gửi, nhưng ở máy kia chưa mở cửa sổ PhoLink.'));
  }

  received(text) {
    if (typeof text !== 'string' || !text) return;
    this.add(text, false);
    if (!$('chat').hidden) return;
    this.unread++;
    this.badge();
    this.viewer.tell(text.length > 120 ? `${text.slice(0, 120)}…` : text);
  }
}
