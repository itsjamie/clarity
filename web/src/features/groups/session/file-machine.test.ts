import { chooseFile, fileProblem, fileView, replaceable, transferStep, fileLimit, uploadOf, type Intent, type MediaFacts, type Selection, type Transfer } from './file-machine';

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

it('takes a voice message or a video only as the one it asked for, and a still of a video as its small picture', () => {
  const video: Intent = { kind: 'download', name: 'trip.mp4', size: 40_000_000, format: 'video' };
  const reply = { type: 'media', kind: 'video', name: 'trip.mp4', size: 40_000_000 } as const;
  const answer = (intent: Intent, more: object = {}) => transferStep(ready, intent, { kind: 'response', reply: { ...reply, ...more } }).kind;
  expect(answer(video)).toBe('receiving');
  expect(answer(video, { kind: 'voice' })).toBe('failed');
  expect(answer(video, { name: 'other.mp4' })).toBe('failed');
  expect(answer({ ...video, size: 60_000_000 }, { size: 60_000_000 })).toBe('failed');
  expect(answer(preview)).toBe('failed');
  expect(answer(preview, { name: 'still.jpg', size: 9000 })).toBe('receiving');
  expect(answer(preview, { name: 'still.jpg' })).toBe('failed');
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

it('takes a video only from a server with room for them, and says how much room there is', () => {
  const MB = 1024 * 1024;
  const file = (name: string, size = 1) => Object.defineProperty(new File(['x'], name), 'size', { value: size });
  const pictures = 'Choose a PNG, JPEG or TXT file up to 4 MB';
  for (const name of ['trip.mp4', 'trip.webm', 'IMG_1.MOV', 'trip.m4v']) {
    expect(fileProblem(file(name, 50 * MB), 50 * MB)).toBeUndefined();
    expect(fileProblem(file(name))).toBe(pictures + '.');
  }
  expect(fileProblem(file('trip.mp4', 50 * MB + 1), 50 * MB)).toBe('This video is 51 MB. Choose one up to 50 MB.');
  expect(fileProblem(file('trip.avi'), 50 * MB)).toBe(pictures + ', or an MP4, MOV or WebM video up to 50 MB.');
  expect(fileProblem(file('tent.png', 4 * MB), 50 * MB)).toBeUndefined();
  expect(fileProblem(file('tent.png', 4 * MB + 1))).toBe(pictures + '.');
  expect(fileProblem(file('notes.txt', 0))).toBe(pictures + '.');
});

describe('a video that is read first', () => {
  const file = new File(['film'], 'trip.mp4');
  const read = { kind: 'read', nonce: 'a', file } as const;
  const video = { file, media: { kind: 'video', milliseconds: 65_000 } satisfies MediaFacts };
  const reading = chooseFile({ kind: 'empty' }, read);

  it('waits until it is known, and then for Send', () => {
    expect(reading).toEqual({ kind: 'reading', nonce: 'a', file });
    expect(chooseFile(reading, { kind: 'send' })).toBe(reading);
    expect(chooseFile(reading, { kind: 'known', nonce: 'a', video })).toEqual({ kind: 'chosen', nonce: 'a', ...video });
    expect(chooseFile(reading, { kind: 'known', nonce: 'a' })).toEqual({ kind: 'invalid', error: 'This video can’t be read. Choose another one.' });
  });

  it('changes nothing once it was taken away or replaced', () => {
    const empty = chooseFile(reading, { kind: 'cancel' });
    expect(empty).toEqual({ kind: 'empty' });
    expect(chooseFile(empty, { kind: 'known', nonce: 'a', video })).toBe(empty);
    const other = chooseFile(reading, { ...read, nonce: 'b' });
    expect(chooseFile(other, { kind: 'known', nonce: 'a', video })).toBe(other);
    const picture = chooseFile(reading, { kind: 'select', nonce: 'c', file: new File(['pixels'], 'tent.png') });
    expect(chooseFile(picture, { kind: 'known', nonce: 'a' })).toBe(picture);
  });

  it('has the place of a file, but takes it from none that is on its way or being made', () => {
    expect(chooseFile(reading, { kind: 'record', of: 'voice', nonce: 'b' })).toBe(reading);
    const recording = chooseFile({ kind: 'empty' }, { kind: 'record', of: 'voice', nonce: 'b' });
    expect(chooseFile(recording, read)).toBe(recording);
    const sending = chooseFile(chooseFile(reading, { kind: 'known', nonce: 'a', video }), { kind: 'send' });
    expect(chooseFile(sending, { ...read, nonce: 'b' })).toBe(sending);
  });
});

describe('a recording', () => {
  const facts: MediaFacts = { kind: 'voice', milliseconds: 12_000, waveform: [3, 9], recorded: true };
  const file = new File(['sound'], 'voice-message.webm');
  const other = { kind: 'select', nonce: 'b', file: new File(['text'], 'a.txt') } as const;
  const running = chooseFile({ kind: 'empty' }, { kind: 'record', of: 'voice', nonce: 'a' });
  const done = chooseFile(running, { kind: 'select', nonce: 'a', file, media: facts });

  it('has the place while it is made, and gives it to nothing else', () => {
    expect(running).toEqual({ kind: 'recording', of: 'voice', nonce: 'a' });
    expect(chooseFile(running, other)).toBe(running);
    expect(chooseFile(running, { kind: 'record', of: 'voice', nonce: 'b' })).toBe(running);
    expect(chooseFile(running, { kind: 'refuse', nonce: 'b', error: 'late' })).toBe(running);
    expect(chooseFile(running, { kind: 'send' })).toBe(running);
    expect(chooseFile(running, { kind: 'refuse', nonce: 'a', error: 'No microphone.' })).toEqual({ kind: 'invalid', error: 'No microphone.' });
    expect(done).toEqual({ kind: 'chosen', nonce: 'a', file, media: facts });
  });

  it('exists only here, so no other file takes its place, also not after a failure', () => {
    expect(chooseFile(done, other)).toBe(done);
    expect(chooseFile(done, { kind: 'record', of: 'voice', nonce: 'b' })).toBe(done);
    const failed = chooseFile(chooseFile(done, { kind: 'send' }), { kind: 'error', nonce: 'a', error: 'failed' });
    expect(chooseFile(failed, other)).toBe(failed);
    for (const state of [running, done, failed]) expect(replaceable(state)).toBe(false);
    // A film from the disk is still there.
    const film = chooseFile({ kind: 'empty' }, { kind: 'select', nonce: 'c', file, media: { kind: 'video', milliseconds: 1 } });
    expect(chooseFile(film, other).kind).toBe('chosen');
    expect(chooseFile(film, { kind: 'record', of: 'voice', nonce: 'd' })).toBe(film);
    expect(replaceable(film)).toBe(true);
    const broken = chooseFile(chooseFile(film, { kind: 'send' }), { kind: 'error', nonce: 'c', error: 'failed' });
    expect(chooseFile(broken, { kind: 'cancel' })).toEqual({ kind: 'empty' });
  });

  it('comes back when someone cancels its upload, and goes with the next cancel', () => {
    const sending = chooseFile(done, { kind: 'send', replyTo: { id: 'q', revision: 0 } });
    const back = chooseFile(sending, { kind: 'cancel' });
    const failed = chooseFile(sending, { kind: 'error', nonce: 'a', error: 'offline' });
    expect(chooseFile(failed, { kind: 'cancel' })).toEqual(back);
    // It can answer something else now.
    expect(back).toEqual(done);
    expect(chooseFile(back, { kind: 'sent', nonce: 'a' })).toBe(back);
    expect(chooseFile(back, { kind: 'cancel' })).toEqual({ kind: 'empty' });
  });

  it('can be taken out to look at it again, but not while it is on its way', () => {
    expect(chooseFile(done, { kind: 'record', of: 'video', nonce: 'a' })).toEqual({ kind: 'recording', of: 'video', nonce: 'a' });
    const sending = chooseFile(done, { kind: 'send' });
    for (const state of [sending, chooseFile(sending, { kind: 'error', nonce: 'a', error: 'failed' })]) {
      expect(chooseFile(state, { kind: 'record', of: 'video', nonce: 'a' })).toBe(state);
    }
  });

  it('gives its place back when nothing comes of it, and no other place', () => {
    expect(chooseFile(running, { kind: 'release', nonce: 'a' })).toEqual({ kind: 'empty' });
    expect(chooseFile(running, { kind: 'release', nonce: 'b' })).toBe(running);
    expect(chooseFile(done, { kind: 'release', nonce: 'a' })).toBe(done);
  });

  it('does not come back after it was canceled', () => {
    const canceled = chooseFile(running, { kind: 'cancel' });
    expect(canceled).toEqual({ kind: 'empty' });
    const again = chooseFile(canceled, { kind: 'record', of: 'voice', nonce: 'b' });
    expect(chooseFile(again, { kind: 'select', nonce: 'a', file, media: facts })).toBe(again);
  });

  it('answers the same message with every try, until that one is gone', () => {
    const replyTo = { id: 'q', revision: 0 };
    const sending = chooseFile(done, { kind: 'send', replyTo }) as Extract<Selection, { kind: 'sending' }>;
    expect(sending).toMatchObject({ kind: 'sending', replyTo });
    const failed = chooseFile(sending, { kind: 'error', nonce: 'a', error: 'offline' });
    expect(chooseFile(failed, { kind: 'send', replyTo: { id: 'z', revision: 1 } })).toEqual(sending);
    const gone = chooseFile(sending, { kind: 'error', nonce: 'a', error: 'gone', answerGone: true });
    expect(chooseFile(gone, { kind: 'send' })).toEqual({ kind: 'sending', nonce: 'a', file, media: facts });
  });
});

it('tells the server about a file what it has to know', () => {
  const picture = new File(['pixels'], 'tent.png');
  expect(uploadOf({ file: picture, nonce: 'a' })).toEqual({ action: { type: 'upload', name: 'tent.png', size: 6, nonce: 'a', body: 'Shared a file' }, parts: [picture] });
  const film = new File(['film'], 'trip.mp4');
  const still = new Blob(['still']);
  const replyTo = { id: 'q', revision: 0 };
  expect(uploadOf({ file: film, nonce: 'b', replyTo, media: { kind: 'video', milliseconds: 65_000, width: 640, height: 360, still } })).toEqual({
    action: { type: 'uploadMedia', kind: 'video', name: 'trip.mp4', size: 4, nonce: 'b', body: 'Video (1:05)', replyTo, milliseconds: 65_000, width: 640, height: 360, poster: 5 },
    parts: [still, film],
  });
});

it('only the current read can present an image or a transfer error', () => {
  const idle = { kind: 'idle' } as const;
  const pending = fileView(idle, { kind: 'start', ticket: 1 });
  const finish = { kind: 'finish', ticket: 1, result: { kind: 'picture', image: {} as ImageBitmap, file: new Blob() } } as const;
  expect(fileView(pending, finish)).toBe(finish.result);
  expect(fileView(pending, { ...finish, result: idle })).toBe(idle);
  expect(fileView(pending, { ...finish, result: { kind: 'error', error: 'failed' } }).kind).toBe('error');
  const other = fileView(pending, { kind: 'start', ticket: 2 });
  expect(fileView(other, finish)).toBe(other);
  expect(fileView(fileView(pending, { kind: 'dismiss' }), finish)).toEqual(idle);
});
