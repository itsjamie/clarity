import { chooseFile, fileView, transferStep, fileLimit, type Intent, type Transfer } from './file-machine';

const upload: Intent = { kind: 'upload', nonce: 'ticket' };
const preview: Intent = { kind: 'preview' };
const download: Intent = { kind: 'download', name: 'test.txt', size: 4097, format: 'text' };
const ready: Transfer = { kind: 'authorizing' };
const content = { type: 'content', name: 'test.txt', size: 4097, kind: 'text' } as const;

it('requires authentication and upload permission in order and the original receipt', () => {
  const signing = transferStep({ kind: 'challenge' }, upload, { kind: 'challenge' });
  expect(signing.kind).toBe('signing');
  const authenticating = transferStep(signing, upload, { kind: 'signed' });
  expect(authenticating.kind).toBe('authenticating');
  expect(transferStep(authenticating, upload, { kind: 'authenticated' })).toEqual(ready);
  const permission = { kind: 'response', reply: { type: 'ready' } } as const;
  expect(transferStep(authenticating, upload, permission).kind).toBe('failed');
  const sending = transferStep(ready, upload, permission);
  expect(sending.kind).toBe('sending');
  const receipt = (nonce: string) => transferStep(sending, upload, { kind: 'response', reply: { type: 'stored', nonce } });
  expect(receipt('old').kind).toBe('failed');
  const stored = receipt('ticket');
  expect(stored.kind).toBe('stored');
  expect(transferStep(stored, upload, { kind: 'stop' })).toBe(stored);
  for (const state of [signing, authenticating, ready, sending]) {
    const ended = transferStep(state, upload, { kind: 'stop' });
    expect(ended.kind).toBe('failed');
    expect(transferStep(ended, upload, { kind: 'signed' })).toBe(ended);
  }
  expect(transferStep(ready, upload, { kind: 'response', reply: { type: 'error', error: 'forbidden' } }))
    .toEqual({ kind: 'failed', error: 'forbidden' });
});

it('requires matching metadata and exact chunk lengths for downloads and previews', () => {
  const receiving = transferStep(ready, download, { kind: 'response', reply: content });
  expect(receiving).toEqual({ kind: 'receiving', remaining: 4097 });
  expect(transferStep(receiving, download, { kind: 'chunk', size: 1 }).kind).toBe('failed');
  const end = transferStep(receiving, download, { kind: 'chunk', size: 4096 });
  expect(end).toEqual({ kind: 'receiving', remaining: 1 });
  const complete = transferStep(end, download, { kind: 'chunk', size: 1 });
  expect(complete.kind).toBe('complete');
  expect(transferStep(complete, download, { kind: 'stop' })).toBe(complete);
  for (const reply of [{ ...content, size: 0 }, { ...content, size: fileLimit + 1 },
    { ...content, name: 'other.txt' }, { ...content, kind: 'png' as const }]) {
    expect(transferStep(ready, download, { kind: 'response', reply }).kind).toBe('failed');
  }
  expect(transferStep(ready, preview, { kind: 'response', reply: content }).kind).toBe('failed');
  expect(transferStep(ready, preview, { kind: 'response', reply: { ...content, name: 'preview.png', kind: 'png' } }).kind)
    .toBe('receiving');
});

it('preserves nonce on retry and ignores stale completions after replacement or cancel', () => {
  const empty = { kind: 'empty' } as const;
  const file = new File(['text'], 'a.txt');
  const pick = { kind: 'select', nonce: 'a', file } as const;
  expect(chooseFile(empty, { ...pick, file: new File(['x'], 'a.exe') }).kind).toBe('invalid');
  expect(chooseFile(empty, { ...pick, file: new File([], 'a.txt') }).kind).toBe('invalid');
  const chosen = chooseFile(empty, pick);
  expect(chosen.kind).toBe('chosen');
  const sending = chooseFile(chosen, { kind: 'send' });
  expect(sending.kind).toBe('sending');
  expect(chooseFile(sending, { ...pick, nonce: 'late' })).toBe(sending);
  const retry = chooseFile(sending, { kind: 'error', error: 'failed', nonce: 'a' });
  expect(retry.kind).toBe('retry');
  expect(chooseFile(retry, { kind: 'send' })).toEqual(sending);
  const done = { kind: 'sent', nonce: 'a' } as const;
  expect(chooseFile(sending, done).kind).toBe('sent');
  const other = chooseFile(chooseFile(retry, { ...pick, nonce: 'b' }), { kind: 'send' });
  expect(chooseFile(other, done)).toBe(other);
  expect(chooseFile(chooseFile(sending, { kind: 'cancel' }), done)).toEqual(empty);
});

it('only the current read can present an image or a transfer error', () => {
  const idle = { kind: 'idle' } as const;
  const pending = fileView(idle, { kind: 'start', ticket: 1 });
  const finish = { kind: 'finish', ticket: 1, result: { kind: 'preview', image: {} as ImageBitmap } } as const;
  expect(fileView(pending, finish)).toBe(finish.result);
  expect(fileView(pending, { ...finish, result: idle })).toBe(idle);
  expect(fileView(pending, { ...finish, result: { kind: 'error', error: 'failed' } }).kind).toBe('error');
  const other = fileView(pending, { kind: 'start', ticket: 2 });
  expect(fileView(other, finish)).toBe(other);
  expect(fileView(fileView(pending, { kind: 'dismiss' }), finish)).toEqual(idle);
});
