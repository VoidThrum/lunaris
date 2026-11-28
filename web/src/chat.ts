// The chat of a computer's sessions (SignalingMessage::ChatMessage in
// common/src/lib.rs): the people watching it and the person at it write to
// each other and name the files they sent. Lines go through the server,
// which says who wrote them; files go over a file-transfer connection
// (fileSession.ts). Pure (tests: tests/chat.test.ts).

/** A file named in a line: it is on the computer at `path`. */
export type ChatFile = { name: string; size: number; path?: string };

export type ChatLine = {
  id: string;
  text: string;
  file?: ChatFile;
  /** The writer's name ('' when the server gave none). */
  from: string;
  /** Written at the computer itself. */
  fromHost: boolean;
  /** Written on this page. */
  mine: boolean;
  /** Milliseconds since 1970 (the server's clock). */
  sentAt: number;
};

/** The limits of the server (common/src/lib.rs `CHAT_MAX_*`), in bytes. */
export const CHAT_MAX_TEXT = 4000;
export const CHAT_MAX_FILE_NAME = 255;
/** Lines kept on the page; older ones go. */
export const CHAT_KEEP = 500;

const bytes = (s: string) => new TextEncoder().encode(s).length;

let seq = 0;
/** An id for a line written here. */
export const newChatId = (): string => {
  seq += 1;
  return `${Date.now().toString(36)}-${seq.toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
};

/**
 * What to send for a line written here, or null when there is nothing to
 * say or it is over a limit (the server would drop it).
 */
export const chatPayload = (hostId: string, id: string, text: string, file?: ChatFile) => {
  const clean = text.trim();
  if (!clean && !file) return null;
  if (bytes(clean) > CHAT_MAX_TEXT) return null;
  if (file && (!file.name || bytes(file.name) > CHAT_MAX_FILE_NAME)) return null;
  return { type: 'ChatMessage' as const, payload: { host_id: hostId, id, text: clean, ...(file ? { file } : {}) } };
};

/** Whether `text` is short enough to send. */
export const chatTextFits = (text: string) => bytes(text.trim()) <= CHAT_MAX_TEXT;

/**
 * A line as the server passed it on, or null when it is not one. `sent`:
 * the ids of the lines written on this page.
 */
export const chatLineFrom = (payload: unknown, sent: ReadonlySet<string>): ChatLine | null => {
  const p = payload as Record<string, unknown> | null;
  if (!p || typeof p.id !== 'string' || !p.id) return null;
  const text = typeof p.text === 'string' ? p.text : '';
  const f = p.file as Record<string, unknown> | null | undefined;
  const file: ChatFile | undefined =
    f && typeof f.name === 'string' && f.name
      ? { name: f.name, size: Number(f.size) || 0, ...(typeof f.path === 'string' && f.path ? { path: f.path } : {}) }
      : undefined;
  if (!text && !file) return null;
  const fromHost = p.from_host === true;
  return {
    id: p.id,
    text,
    file,
    from: typeof p.from === 'string' ? p.from : '',
    fromHost,
    mine: !fromHost && sent.has(p.id),
    sentAt: typeof p.sent_at === 'number' ? p.sent_at : Date.now(),
  };
};

/** `lines` with `line` at its end; the same line twice is kept once. */
export const addChatLine = (lines: ChatLine[], line: ChatLine): ChatLine[] => {
  if (lines.some(l => l.id === line.id && l.fromHost === line.fromHost && l.from === line.from)) return lines;
  const next = [...lines, line];
  return next.length > CHAT_KEEP ? next.slice(next.length - CHAT_KEEP) : next;
};

/** "14:05" for a line's time. */
export const chatTime = (ms: number): string => {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, '0');
  return `${two(d.getHours())}:${two(d.getMinutes())}`;
};
