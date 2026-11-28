import { useCallback, useEffect, useRef, useState } from 'react';
import { FileSession, humanSize, joinRemote, type Transfer } from '../fileSession';
import { chatTextFits, chatTime, type ChatFile, type ChatLine } from '../chat';
import { t } from '../i18n';

// The chat of a computer's sessions, beside the stream: the people watching
// the computer and the person at it write to each other and send files.
// Lines come and go through the stream's own connection (StreamPlayer); a
// file goes to the computer's Downloads/Lunaris folder over a file-transfer
// connection of this panel (fileSession.ts), and the line that names it
// follows. The whole file manager stays one button away.

type Props = {
  open: boolean;
  hostId: string;
  hostName: string;
  wsUrl: string;
  lines: ChatLine[];
  /** Sends a line; false when it could not be sent now. */
  onSend: (text: string, file?: ChatFile) => boolean;
  /** Files may be sent and fetched (file transfer is on, the computer has files). */
  files: boolean;
  /** Files to send as soon as possible (dropped on the stream). */
  dropped?: File[];
  onDroppedTaken: () => void;
  onBrowse: () => void;
  onClose: () => void;
};

/** A file on its way, to the computer or from it. */
type Job = { id: string; name: string; size: number; done: number; direction: 'up' | 'down'; state: 'running' | 'failed'; message?: string; cancelled?: boolean };

const canSaveAs = () => typeof (window as any).showSaveFilePicker === 'function';

export default function ChatPanel({ open, hostId, hostName, wsUrl, lines, onSend, files, dropped, onDroppedTaken, onBrowse, onClose }: Props) {
  const [text, setText] = useState('');
  const [jobs, setJobs] = useState<Job[]>([]);
  const jobsRef = useRef<Job[]>([]);
  const [notice, setNotice] = useState('');
  const [dragOver, setDragOver] = useState(false);
  const sessionRef = useRef<Promise<FileSession> | null>(null);
  const queueRef = useRef<Promise<void>>(Promise.resolve());
  const listRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInput = useRef<HTMLInputElement | null>(null);
  const seqRef = useRef(0);

  const refresh = useCallback(() => setJobs([...jobsRef.current]), []);

  // The file-transfer connection: made when the first file needs it, kept
  // until the panel goes; made again after it closed.
  const session = useCallback((): Promise<FileSession> => {
    if (!sessionRef.current) {
      const s = new FileSession({ wsUrl, hostId, onClose: () => { sessionRef.current = null; } });
      const made = s.connect().then(() => s);
      made.catch(() => { if (sessionRef.current === made) sessionRef.current = null; });
      sessionRef.current = made;
    }
    return sessionRef.current;
  }, [wsUrl, hostId]);

  useEffect(() => () => {
    const made = sessionRef.current;
    sessionRef.current = null;
    made?.then(s => s.close()).catch(() => { /* never connected */ });
  }, [wsUrl, hostId]);

  // The newest line stays in view.
  useEffect(() => {
    const el = listRef.current;
    if (el && open) el.scrollTop = el.scrollHeight;
  }, [lines, jobs, open]);

  useEffect(() => {
    if (open) inputRef.current?.focus();
  }, [open]);

  const newJob = (name: string, size: number, direction: 'up' | 'down'): Job => {
    seqRef.current += 1;
    const job: Job = { id: `c${Date.now().toString(36)}${seqRef.current}`, name, size, done: 0, direction, state: 'running' };
    jobsRef.current = [...jobsRef.current, job];
    refresh();
    return job;
  };
  const endJob = (job: Job, error?: string) => {
    if (error && !job.cancelled) {
      job.state = 'failed';
      job.message = error;
    } else {
      jobsRef.current = jobsRef.current.filter(j => j !== job);
    }
    refresh();
  };
  const lastShown = useRef(0);
  const progress = () => {
    const now = performance.now();
    if (now - lastShown.current > 200) { lastShown.current = now; refresh(); }
  };

  // One file after the other, in the order they were given.
  const sendFiles = useCallback((list: File[]) => {
    if (!list.length) return;
    if (!files) { setNotice(t('File transfer is turned off in Settings')); return; }
    setNotice('');
    for (const file of list) {
      const job = newJob(file.name, file.size, 'up');
      queueRef.current = queueRef.current.then(async () => {
        if (job.cancelled) { endJob(job); return; }
        try {
          const s = await session();
          const h = s.hello!;
          const tr: Transfer = {
            id: job.id,
            direction: 'up',
            name: file.name,
            remotePath: joinRemote(joinRemote(h.downloads, 'Lunaris', h.sep), file.name, h.sep),
            size: file.size,
            done: 0,
            state: 'running',
          };
          await s.upload(tr, file, () => { job.done = tr.done; progress(); }, () => !!job.cancelled);
          if (tr.state === 'done' || tr.state === 'skipped') {
            onSend('', { name: file.name, size: file.size, path: tr.remotePath });
          }
          endJob(job);
        } catch (e) {
          endJob(job, (e as Error).message);
        }
      });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [files, session, onSend]);

  // Files dropped on the stream come here.
  useEffect(() => {
    if (dropped?.length) {
      sendFiles(dropped);
      onDroppedTaken();
    }
  }, [dropped, sendFiles, onDroppedTaken]);

  const save = async (file: ChatFile) => {
    if (!file.path) return;
    if (!files) { setNotice(t('File transfer is turned off in Settings')); return; }
    setNotice('');
    // Asked now, while the click still counts for the browser.
    let handle: any = null;
    if (canSaveAs()) {
      try { handle = await (window as any).showSaveFilePicker({ suggestedName: file.name }); } catch { return; }
    }
    const job = newJob(file.name, file.size, 'down');
    queueRef.current = queueRef.current.then(async () => {
      if (job.cancelled) { endJob(job); return; }
      try {
        const s = await session();
        const tr: Transfer = { id: job.id, direction: 'down', name: file.name, remotePath: file.path!, size: file.size, done: 0, state: 'running' };
        const step = () => { job.done = tr.done; job.size = tr.size || job.size; progress(); };
        if (handle) {
          const writable = await handle.createWritable();
          try {
            await s.download(tr, (c) => writable.write(c), step, () => !!job.cancelled);
          } finally {
            await writable.close();
          }
        } else {
          const parts: ArrayBuffer[] = [];
          await s.download(tr, (c) => { parts.push(c); }, step, () => !!job.cancelled);
          if (tr.state === 'done') {
            const url = URL.createObjectURL(new Blob(parts));
            const a = document.createElement('a');
            a.href = url;
            a.download = file.name;
            document.body.appendChild(a);
            a.click();
            a.remove();
            setTimeout(() => URL.revokeObjectURL(url), 30000);
          }
        }
        endJob(job);
      } catch (e) {
        endJob(job, (e as Error).message);
      }
    });
  };

  const submit = () => {
    if (!text.trim()) return;
    if (!chatTextFits(text)) { setNotice(t('This message is too long.')); return; }
    if (onSend(text)) {
      setText('');
      setNotice('');
    } else {
      setNotice(t('Not connected: the message was not sent.'));
    }
  };

  if (!open) return null;

  return (
    <div
      className={`chat-panel${dragOver ? ' drag' : ''}`}
      role="dialog"
      aria-label={t('Chat with %1', hostName)}
      onDragOver={(e) => { if (e.dataTransfer.types.includes('Files')) { e.preventDefault(); e.stopPropagation(); setDragOver(true); } }}
      onDragLeave={(e) => { const to = e.relatedTarget as Node | null; if (!to || !e.currentTarget.contains(to)) setDragOver(false); }}
      onDrop={(e) => {
        setDragOver(false);
        if (!e.dataTransfer.files.length) return;
        e.preventDefault();
        e.stopPropagation();
        sendFiles(Array.from(e.dataTransfer.files));
      }}
      onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } }}
    >
      <div className="chat-head">
        <span className="chat-title" title={hostName}>{t('Chat with %1', hostName)}</span>
        <button className="chat-icon" onClick={onBrowse} title={t('Browse the files of the remote computer')} aria-label={t('Browse the files of the remote computer')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" /></svg>
        </button>
        <button className="chat-icon" onClick={onClose} title={t('Close')} aria-label={t('Close')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
        </button>
      </div>

      <div className="chat-lines" ref={listRef} aria-live="polite">
        {!lines.length && !jobs.length && (
          <div className="chat-empty">{t('Write to the person at this computer and to everyone else watching it. Drop a file here to send it to the computer (Downloads/Lunaris).')}</div>
        )}
        {lines.map((l) => (
          <div key={`${l.fromHost ? 'h' : 'c'}:${l.from}:${l.id}`} className={`chat-line${l.mine ? ' mine' : ''}${l.fromHost ? ' host' : ''}`}>
            <div className="chat-meta">
              <span className="chat-from">{l.mine ? t('You') : l.fromHost ? (l.from ? t('%1 (at the computer)', l.from) : hostName) : (l.from || t('Someone'))}</span>
              <span className="chat-time">{chatTime(l.sentAt)}</span>
            </div>
            {l.text && <div className="chat-text">{l.text}</div>}
            {l.file && (
              <div className="chat-file">
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" /><path d="M14 3v5h5" /></svg>
                <span className="chat-file-name" title={l.file.path || l.file.name}>{l.file.name}</span>
                <span className="chat-file-size">{humanSize(l.file.size)}</span>
                {l.file.path && files && (
                  <button className="chat-link" onClick={() => void save(l.file!)}>{t('Save')}</button>
                )}
              </div>
            )}
          </div>
        ))}
        {jobs.map((j) => (
          <div key={j.id} className={`chat-job${j.state === 'failed' ? ' failed' : ''}`}>
            <span className="chat-file-name">{j.direction === 'up' ? '↑' : '↓'} {j.name}</span>
            {j.state === 'failed' ? (
              <>
                <span className="chat-job-note" title={j.message}>{j.message || t('Failed')}</span>
                <button className="chat-link" onClick={() => { jobsRef.current = jobsRef.current.filter(x => x !== j); refresh(); }}>{t('Hide')}</button>
              </>
            ) : (
              <>
                <span className="chat-job-note">{j.size ? `${Math.min(100, Math.floor((j.done / j.size) * 100))}%` : humanSize(j.done)}</span>
                <button className="chat-link" onClick={() => { j.cancelled = true; refresh(); }}>{t('Cancel')}</button>
              </>
            )}
          </div>
        ))}
      </div>

      {notice && <div className="chat-notice" role="status">{notice}</div>}

      <div className="chat-foot">
        <input ref={fileInput} type="file" multiple hidden onChange={(e) => { const list = Array.from(e.target.files || []); e.target.value = ''; sendFiles(list); }} />
        <button className="chat-icon" disabled={!files} onClick={() => fileInput.current?.click()} title={files ? t('Send files to the remote computer (Downloads/Lunaris)') : t('File transfer is turned off in Settings')} aria-label={t('Send files to the remote computer (Downloads/Lunaris)')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M21 11.5l-8.5 8.5a5.5 5.5 0 0 1-7.8-7.8l8.5-8.5a3.7 3.7 0 0 1 5.2 5.2l-8.5 8.5a1.8 1.8 0 0 1-2.6-2.6l7.8-7.8" /></svg>
        </button>
        <textarea
          ref={inputRef}
          className="chat-input"
          rows={1}
          value={text}
          placeholder={t('Write a message')}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              submit();
            }
          }}
        />
        <button className="chat-send" disabled={!text.trim()} onClick={submit} title={t('Send')} aria-label={t('Send')}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M4 12l16-8-6 16-3-6z" /></svg>
        </button>
      </div>
    </div>
  );
}
