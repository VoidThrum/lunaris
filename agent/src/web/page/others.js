// Waking a computer that is off, through another one this browser is paired
// with: what each said when it was last signed in to, and the asking.
import { t } from './text.js';

/** What a computer says of this, as it is kept beside it. (An older PhoLink
 *  says nothing; nor does one that lets this device only look.) */
export const readOthers = (about) => ({
  macs: Array.isArray(about.macs) ? about.macs.filter((m) => typeof m === 'string' && /^[0-9a-f]{2}(:[0-9a-f]{2}){5}$/.test(m)).slice(0, 4) : [],
  wakes: about.wakes_others === true,
});

/** Who could wake `computer`. */
export const helpers = (list, computer) => (computer?.macs?.length ? list.filter((m) => m.wakes === true && m.place !== computer.place) : []);

/** Asks over a signed-in `line` ({send}); what came of it: the computer's word,
 *  or 'silent'. `heard` is called with what comes. */
export const ask = (line, macs, heard, wait = 8000) => new Promise((done) => {
  const late = setTimeout(() => done('silent'), wait);
  heard((text) => {
    let m;
    try { m = JSON.parse(text); } catch { return; }
    if (m?.type !== 'WokeOther') return;
    clearTimeout(late);
    done(String(m.payload?.status ?? ''));
  });
  line.send(JSON.stringify({ type: 'WakeOther', payload: { target_id: 'this', macs } }));
});

/** What came of it, for a person. */
export const told = (status, computer, helper) => {
  if (status === 'sent') return t('{0} đã gửi lệnh bật {1}. Chờ một đến hai phút rồi bấm vào {1}. Nếu vẫn không được: máy đó phải bật Wake-on-LAN trong BIOS và card mạng, thường phải cắm dây.', helper, computer);
  if (status === 'off') return t('{0} chưa cho phép bật máy khác. Ở máy đó, mở PhoLink, phần Cài đặt.', helper);
  if (status === 'slow') return t('Vừa gửi rồi. Chờ vài giây rồi thử lại.');
  return t('{0} không gửi được lệnh bật {1}.', helper, computer);
};
