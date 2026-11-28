// The chat of a computer's sessions (src/chat.ts).
// Run: npm run test:chat   (node --test, no packages needed)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CHAT_KEEP, CHAT_MAX_TEXT, addChatLine, chatLineFrom, chatPayload, chatTextFits, chatTime, newChatId, type ChatLine } from '../src/chat.ts';

test('a line written here is trimmed and names its computer', () => {
  assert.deepEqual(chatPayload('h1', 'm1', '  hello \n'), { type: 'ChatMessage', payload: { host_id: 'h1', id: 'm1', text: 'hello' } });
  const file = { name: 'a.txt', size: 3, path: '/home/me/Downloads/Lunaris/a.txt' };
  assert.deepEqual(chatPayload('h1', 'm2', '', file), { type: 'ChatMessage', payload: { host_id: 'h1', id: 'm2', text: '', file } });
});

test('nothing to say, or over a limit, is not sent', () => {
  assert.equal(chatPayload('h1', 'm1', '  \n '), null);
  assert.equal(chatPayload('h1', 'm1', 'x'.repeat(CHAT_MAX_TEXT + 1)), null);
  assert.notEqual(chatPayload('h1', 'm1', 'x'.repeat(CHAT_MAX_TEXT)), null);
  // The limit is in bytes: "ế" is three.
  assert.equal(chatTextFits('ế'.repeat(1333)), true);
  assert.equal(chatTextFits('ế'.repeat(1334)), false);
  assert.equal(chatPayload('h1', 'm1', '', { name: '', size: 1 }), null);
  assert.equal(chatPayload('h1', 'm1', '', { name: 'n'.repeat(256), size: 1 }), null);
});

test('ids differ', () => {
  const ids = new Set(Array.from({ length: 200 }, newChatId));
  assert.equal(ids.size, 200);
  assert.ok([...ids].every(id => id.length <= 64));
});

test('a line from the server says who wrote it', () => {
  const sent = new Set(['m1']);
  const mine = chatLineFrom({ host_id: 'h1', id: 'm1', text: 'hi', from: 'alice', from_host: false, sender: 'c1', sent_at: 5 }, sent);
  assert.deepEqual(mine, { id: 'm1', text: 'hi', file: undefined, from: 'alice', fromHost: false, mine: true, sentAt: 5 });
  const other = chatLineFrom({ id: 'm9', text: 'yo', from: 'bob', sent_at: 6 }, sent);
  assert.equal(other?.mine, false);
  // The computer's own line is never "mine", whatever its id.
  const host = chatLineFrom({ id: 'm1', text: '', file: { name: 'n.txt', size: 12, path: 'C:\\n.txt' }, from_host: true, sent_at: 7 }, sent);
  assert.deepEqual(host, { id: 'm1', text: '', file: { name: 'n.txt', size: 12, path: 'C:\\n.txt' }, from: '', fromHost: true, mine: false, sentAt: 7 });
});

test('what is not a line is dropped', () => {
  const none = new Set<string>();
  assert.equal(chatLineFrom(null, none), null);
  assert.equal(chatLineFrom({ text: 'no id' }, none), null);
  assert.equal(chatLineFrom({ id: 'm1', text: '' }, none), null);
  assert.equal(chatLineFrom({ id: 'm1', text: 5, file: { name: '' } }, none), null);
});

test('lines are kept once, the oldest go', () => {
  const line = (id: string, from = 'a'): ChatLine => ({ id, text: id, from, fromHost: false, mine: false, sentAt: 1 });
  let lines: ChatLine[] = [];
  lines = addChatLine(lines, line('1'));
  assert.equal(addChatLine(lines, line('1')), lines);
  // The same id from someone else is another line.
  assert.equal(addChatLine(lines, line('1', 'b')).length, 2);
  for (let i = 2; i <= CHAT_KEEP + 5; i += 1) lines = addChatLine(lines, line(String(i)));
  assert.equal(lines.length, CHAT_KEEP);
  assert.equal(lines[0].id, '6');
});

test('the time of a line', () => {
  assert.match(chatTime(Date.UTC(2026, 0, 1, 9, 5)), /^\d\d:\d\d$/);
});
