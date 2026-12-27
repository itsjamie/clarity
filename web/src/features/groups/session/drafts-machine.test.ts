import type { ChannelMessage } from '@/generated/protocol';
import type { Read } from './channel-machine';
import { canEdit, draftOf, draftsAfter, draftTransition, editTransition, emptyDraft, recordingsLost, retainDrafts, type Draft, type Editor, type EditorEvent } from './drafts-machine';
import type { PickEvent } from './file-machine';

const at = { groupId: 'g', channelId: 'c' };
const post = (nonce: string, body: string, replyTo?: { id: string; revision: number }) =>
  ({ type: 'postMessage', ...at, nonce, body, replyTo }) as const;
const typed = draftTransition(emptyDraft, { kind: 'input', body: 'hello' });
const sending = draftTransition(typed, { kind: 'submit', post: post('n', 'hello'), at: 7 });
const more = draftTransition(sending, { kind: 'input', body: 'and more' });
const plain = { kind: 'plain' } as const;
const busy = { kind: 'refused', error: 'unavailable' } as const;

describe('composer draft', () => {
  it('keeps a changed or deleted reply unavailable until cancellation or reselection', () => {
    const original = { id: 'm', author: 'mara', body: 'Who drives?', sentAt: 5, revision: 0 };
    const choice = { kind: 'replying', original } as const;
    const answering = draftTransition(typed, { kind: 'reply', choice });
    const page = (messages: ChannelMessage[], query: Read = { type: 'history', ...at }) => ({
      kind: 'page', shown: { query, page: { type: 'messages', ...at, messages, hasOlder: false } },
    } as const);
    const search = page([], { type: 'searchMessages', query: 'tent', ...at });
    expect(draftTransition(answering, search)).toBe(answering);
    const changed = { ...original, revision: 1 };
    for (const update of [page([]), page([changed])]) {
      const stale = draftTransition(answering, update);
      expect(stale).toEqual({ ...typed, reply: { kind: 'unavailable' } });
      expect(draftTransition(stale, search)).toBe(stale);
      expect(draftTransition(stale, page([original]))).toBe(stale);
      expect(draftTransition(stale, { kind: 'reply', choice: plain })).toEqual(typed);
      const newer = { kind: 'replying', original: changed } as const;
      expect(draftTransition(stale, { kind: 'reply', choice: newer }).reply).toBe(newer);
    }
  });

  it('holds a chosen file until it was shared, and says once how that went', () => {
    const file = new File(['text'], 'plans.txt');
    const step = (draft: Draft, event: PickEvent) => draftTransition(draft, { kind: 'file', event });
    const chosen = step(typed, { kind: 'select', file, nonce: 'f' });
    expect(chosen).toEqual({ ...typed, file: { kind: 'chosen', file, nonce: 'f' } });
    // Typing goes on beside it, also during the upload.
    const uploading = step(chosen, { kind: 'send' });
    expect(draftTransition(uploading, { kind: 'input', body: 'more' })).toMatchObject({ body: 'more', file: { kind: 'sending' } });
    const shared = step(uploading, { kind: 'sent', nonce: 'f' });
    expect(shared.file).toEqual({ kind: 'sent' });
    expect(draftTransition(shared, { kind: 'input', body: 'hello' })).toEqual(typed);
    expect(step(shared, { kind: 'sent', nonce: 'f' })).toBe(shared);
    const failed = step(uploading, { kind: 'error', nonce: 'f', error: 'why' });
    expect(draftTransition(failed, { kind: 'input', body: 'hello' }).file).toMatchObject({ kind: 'retry', file });
    const refused = step(typed, { kind: 'select', file: new File([], 'empty.txt'), nonce: 'g' });
    expect(draftTransition(refused, { kind: 'input', body: 'hello' })).toEqual(typed);
    expect(step(failed, { kind: 'cancel' })).toEqual(typed);
  });

  it('lets a voice message or a video take the reply along, and another file leave it', () => {
    const answering = draftTransition(typed, { kind: 'reply', choice: { kind: 'replying', original: { id: 'q' } as ChannelMessage } });
    const send = (event: Partial<Extract<PickEvent, { kind: 'select' }>>) => draftTransition(
      draftTransition(answering, { kind: 'file', event: { kind: 'select', file: new File(['x'], 'plans.txt'), nonce: 'f', ...event } }),
      { kind: 'file', event: { kind: 'send', replyTo: { id: 'q', revision: 0 } } });
    expect(send({ media: { kind: 'voice', milliseconds: 900 } })).toMatchObject({ body: 'hello', reply: plain, file: { kind: 'sending', replyTo: { id: 'q' } } });
    expect(send({})).toMatchObject({ reply: { kind: 'replying' }, file: { kind: 'sending' } });
  });

  describe('a voice message that answers something', () => {
    const choice = (id: string) => ({ kind: 'replying', original: { id } as ChannelMessage }) as const;
    const step = (draft: Draft, ...events: PickEvent[]) => events.reduce((draft, event) => draftTransition(draft, { kind: 'file', event }), draft);
    const answering = draftTransition(typed, { kind: 'reply', choice: choice('q') });
    const chosen = step(answering, { kind: 'select', file: new File(['x'], 'Voice message.webm'), nonce: 'v', media: { kind: 'voice', milliseconds: 900, recorded: true } });
    const uploading = step(chosen, { kind: 'send', replyTo: { id: 'q', revision: 0 } });
    const failed = step(uploading, { kind: 'error', nonce: 'v', error: 'why' });
    const newer = (draft: Draft) => draftTransition(draft, { kind: 'reply', choice: choice('k') });

    it('has its reply again when the upload is canceled, on its way or after it failed', () => {
      expect(uploading.reply).toEqual(plain);
      expect(step(uploading, { kind: 'cancel' })).toEqual(chosen);
      expect(step(failed, { kind: 'cancel' })).toEqual(chosen);
      expect(step(failed, { kind: 'send' }, { kind: 'cancel' })).toEqual(chosen);
    });

    it('remembers a deletion during the upload when cancel brings back the reply', () => {
      const deleted = draftTransition(uploading, { kind: 'page', shown: {
        query: { type: 'history', ...at }, page: { type: 'messages', ...at, messages: [], hasOlder: false },
      } });
      expect(deleted.file).toBe(uploading.file);
      expect(step(deleted, { kind: 'cancel' }).reply).toEqual({ kind: 'unavailable' });
      expect(step(newer(deleted), { kind: 'cancel' }).reply).toEqual(choice('k'));
    });

    it('is done with it once it arrived', () => {
      const shared = step(uploading, { kind: 'sent', nonce: 'v' });
      expect(shared).toEqual({ ...typed, file: { kind: 'sent' } });
      expect(step(failed, { kind: 'send' }, { kind: 'sent', nonce: 'v' })).toEqual(shared);
    });

    it('leaves a newer reply alone, however the upload goes on', () => {
      expect(step(newer(failed), { kind: 'send' }).reply).toEqual(choice('k'));
      expect(step(newer(uploading), { kind: 'cancel' })).toEqual(newer(chosen));
      expect(step(newer(uploading), { kind: 'sent', nonce: 'v' }).reply).toEqual(choice('k'));
    });
  });

  it('empties the box on submit and keeps only newer text after the matching reply', () => {
    expect(sending).toEqual({ ...emptyDraft, outbox: [{ kind: 'sending', post: post('n', 'hello'), typed: 'hello', at: 7, reply: plain }] });
    expect(more).toEqual({ ...sending, body: 'and more' });
    expect(draftTransition(sending, { kind: 'sent', nonce: 'n', outcome: { kind: 'done' } })).toEqual(emptyDraft);
    expect(draftTransition(more, { kind: 'sent', nonce: 'n', outcome: { kind: 'done' } })).toEqual({ ...emptyDraft, body: 'and more' });
    expect(draftTransition(more, { kind: 'sent', nonce: 'other', outcome: { kind: 'done' } })).toBe(more);
  });

  it('keeps a post that may still succeed until someone sends it again or gives it up', () => {
    for (const failure of [busy, { kind: 'unconfirmed' }, { kind: 'unsent', reason: 'offline' }] as const) {
      const unsent = draftTransition(more, { kind: 'sent', nonce: 'n', outcome: failure });
      expect(unsent).toEqual({ ...more, outbox: [{ kind: 'unsent', post: post('n', 'hello'), typed: 'hello', at: 7, reply: plain, failure }] });
      // The same nonce goes out again.
      expect(draftTransition(unsent, { kind: 'again', nonce: 'n' })).toEqual(more);
      expect(draftTransition(unsent, { kind: 'discard', nonce: 'n' })).toEqual({ ...emptyDraft, body: 'and more' });
      // A late reply to the first attempt has nothing to settle.
      expect(draftTransition(unsent, { kind: 'sent', nonce: 'n', outcome: { kind: 'done' } })).toBe(unsent);
    }
    expect(draftTransition(more, { kind: 'again', nonce: 'n' })).toBe(more);
    expect(draftTransition(more, { kind: 'discard', nonce: 'n' })).toBe(more);
  });

  it('puts the text of a refused post back in front of newer text and says why', () => {
    const refused = { kind: 'refused', error: 'invalid' } as const;
    const back = draftTransition(more, { kind: 'sent', nonce: 'n', outcome: refused });
    expect(back).toEqual({ ...emptyDraft, body: 'hello\nand more', refusal: 'invalid' });
    expect(draftTransition(sending, { kind: 'sent', nonce: 'n', outcome: { kind: 'unsent', reason: 'stale' } }))
      .toEqual({ ...emptyDraft, body: 'hello', refusal: 'stale' });
    expect(draftTransition(back, { kind: 'input', body: 'hello' })).toEqual(typed);
    expect(draftTransition(back, { kind: 'submit', post: post('m', back.body), at: 8 })).not.toHaveProperty('refusal');
    expect(draftTransition(more, { kind: 'sent', nonce: 'other', outcome: refused })).toBe(more);
  });

  it('sends a reply with its post and returns it with the text', () => {
    const original = { id: 'm', author: 'mara', body: 'Who drives?', sentAt: 1, revision: 1 };
    const choice = { kind: 'replying', original } as const;
    const replying = draftTransition(typed, { kind: 'reply', choice });
    const sent = draftTransition(replying, { kind: 'submit', post: post('n', 'hello', { id: 'm', revision: 1 }), at: 7 });
    expect(sent.reply).toEqual(plain);
    // What it answers stays with it, whatever the history shows by then.
    expect(sent.outbox[0]!.reply).toBe(choice);
    const refused = { kind: 'sent', nonce: 'n', outcome: { kind: 'refused', error: 'notFound' } } as const;
    expect(draftTransition(sent, refused)).toMatchObject({ body: 'hello', reply: choice });
    // A reply chosen since then stays.
    const later = draftTransition(sent, { kind: 'reply', choice: { kind: 'replying', original: { ...original, id: 'k' } } });
    expect(draftTransition(later, refused).reply).toEqual(later.reply);
    expect(draftTransition(replying, { kind: 'reply', choice: { kind: 'plain' } })).toEqual(typed);
  });

  it('sends a GIF with the reply and leaves the text alone, however that ends', () => {
    const choice = { kind: 'replying', original: { id: 'm', author: 'mara', body: 'Who drives?', sentAt: 1, revision: 1 } } as const;
    const refusal = { ...more, refusal: 'invalid' } as const;
    const replying = draftTransition(refusal, { kind: 'reply', choice });
    const gif = post('g', 'https://media.gifsnap.com/gifs/a.gif', { id: 'm', revision: 1 });
    const sent = draftTransition(replying, { kind: 'gif', post: gif, at: 8 });
    expect(sent).toEqual({ ...refusal, outbox: [...more.outbox, { kind: 'sending', post: gif, at: 8, reply: choice }] });
    expect(draftTransition(sent, { kind: 'sent', nonce: 'g', outcome: { kind: 'done' } })).toEqual(refusal);
    // Its link belongs in no text box, also when trying again is no use.
    for (const failure of [{ kind: 'unconfirmed' }, { kind: 'refused', error: 'notFound' }, { kind: 'unsent', reason: 'stale' }] as const) {
      const unsent = draftTransition(sent, { kind: 'sent', nonce: 'g', outcome: failure });
      expect(unsent).toEqual({ ...sent, outbox: [...more.outbox, { ...sent.outbox[1], kind: 'unsent', failure }] });
      expect(draftTransition(unsent, { kind: 'again', nonce: 'g' })).toEqual(sent);
      expect(draftTransition(unsent, { kind: 'discard', nonce: 'g' })).toEqual(refusal);
    }
  });

  it('puts back what was typed, and not what went out for it', () => {
    const named = draftTransition(emptyDraft, { kind: 'input', body: 'hi @Mara' });
    const sent = draftTransition(named, { kind: 'submit', post: post('n', 'hi @clr-CCCC-DDDD'), at: 7 });
    expect(draftTransition(sent, { kind: 'sent', nonce: 'n', outcome: { kind: 'refused', error: 'notFound' } }).body).toBe('hi @Mara');
  });

  it('settles several posts in any order', () => {
    const two = draftTransition(more, { kind: 'submit', post: post('m', 'and more'), at: 8 });
    expect(two.outbox.map(item => item.post.nonce)).toEqual(['n', 'm']);
    const second = draftTransition(two, { kind: 'sent', nonce: 'm', outcome: { kind: 'done' } });
    expect(second.outbox).toEqual([{ kind: 'sending', post: post('n', 'hello'), typed: 'hello', at: 7, reply: plain }]);
  });
});

describe('message editor', () => {
  const original = { id: 'm', author: 'me', body: 'original', sentAt: 5, revision: 0 };
  const edit = { kind: 'edit', original, typed: 'Original' } as const;
  const reading: Editor = { kind: 'reading' };
  const editing = editTransition(reading, edit);
  const draft = editTransition(editing, { kind: 'input', typed: 'Half done', body: 'half done' });
  const saving = editTransition(editing, { kind: 'submit' });
  const retired = { kind: 'retired', typed: 'Half done' } as const;
  const page = (messages: ChannelMessage[], hasOlder = false, query: Read = { type: 'history', ...at }): EditorEvent =>
    ({ kind: 'page', shown: { query, page: { type: 'messages', ...at, messages, hasOlder } } });

  it('starts, changes and cancels an independent revision draft', () => {
    const input = { kind: 'input', typed: 'Edited', body: 'edited' } as const;
    expect(editTransition(reading, input)).toBe(reading);
    expect(editing).toEqual({ kind: 'editing', original, typed: 'Original', body: 'original' });
    expect(editTransition(editing, input)).toEqual({ kind: 'editing', original, typed: 'Edited', body: 'edited' });
    expect(editTransition(editing, { kind: 'cancel' })).toEqual(reading);
    for (const kind of ['submit', 'cancel'] as const) expect(editTransition(reading, { kind })).toBe(reading);
  });

  it('moves to another message only while nothing was typed', () => {
    const other = { ...original, id: 'n', body: 'other' };
    const move = { kind: 'edit', original: other, typed: 'Other' } as const;
    expect(canEdit(reading) && canEdit(editing)).toBe(true);
    expect(editTransition(editing, move)).toEqual({ kind: 'editing', original: other, typed: 'Other', body: 'other' });
    for (const state of [draft, saving, retired]) {
      expect(canEdit(state)).toBe(false);
      expect(editTransition(state, move)).toBe(state);
    }
  });

  it('waits for the outcome of its own command', () => {
    expect(saving).toEqual({ kind: 'saving', original, typed: 'Original', body: 'original' });
    const ignored: EditorEvent[] = [{ kind: 'input', typed: 'x', body: 'x' }, { kind: 'cancel' }, { kind: 'submit' }, edit,
      page([]), { kind: 'settle', original: { ...original, revision: 1 }, outcome: { kind: 'done' } }];
    for (const event of ignored) expect(editTransition(saving, event)).toBe(saving);
    expect(editTransition(saving, { kind: 'settle', original, outcome: { kind: 'done' } })).toEqual(reading);
    const failure = { kind: 'refused', error: 'conflict' } as const;
    const failed = editTransition(saving, { kind: 'settle', original, outcome: failure });
    expect(failed).toEqual({ kind: 'editing', original, typed: 'Original', body: 'original', failure });
    expect(editTransition(failed, { kind: 'input', typed: 'again', body: 'again' })).toEqual({ kind: 'editing', original, typed: 'again', body: 'again' });
    expect(editTransition(failed, { kind: 'submit' })).toEqual(saving);
    expect(editTransition(reading, { kind: 'settle', original, outcome: { kind: 'done' } })).toBe(reading);
  });

  it('keeps the text of an edit whose message changed or is gone', () => {
    expect(editTransition(draft, page([{ ...original }]))).toBe(draft);
    expect(editTransition(draft, page([]))).toEqual(retired);
    expect(editTransition(draft, page([{ ...original, revision: 1 }]))).toEqual(retired);
    expect(editTransition(draft, page([{ ...original, revision: 1, body: 'half done' }]))).toEqual(reading);
    expect(editTransition(retired, page([original]))).toBe(retired);
    expect(editTransition(retired, { kind: 'cancel' })).toEqual(reading);
  });

  it('stays open while its message is only not on the page', () => {
    const before = { ...original, id: 'before', sentAt: 4 };
    const after = { ...original, id: 'after', sentAt: 6 };
    const search: Read = { type: 'searchMessages', query: 'tent', ...at };
    expect(editTransition(draft, page([before, after], false, search))).toBe(draft);
    expect(editTransition(draft, page([after], true))).toBe(draft);
    // Here it would be between the two, and there it changed.
    expect(editTransition(draft, page([before, after], true))).toEqual(retired);
    expect(editTransition(draft, page([{ ...original, revision: 1 }], false, search))).toEqual(retired);
  });
});

describe('drafts by conversation', () => {
  const other = { groupId: 'g', channelId: 'd' };
  const drafts = draftsAfter(draftsAfter({}, at, { kind: 'input', body: 'one' }), other, { kind: 'input', body: 'two' });

  it('keeps each conversation apart and forgets an empty draft', () => {
    expect(draftOf(drafts, at).body).toBe('one');
    expect(draftOf(drafts, other).body).toBe('two');
    expect(draftOf(drafts, { groupId: 'x', channelId: 'c' })).toBe(emptyDraft);
    expect(draftsAfter(drafts, at, { kind: 'input', body: '' })).toEqual({ 'g/d': { ...emptyDraft, body: 'two' } });
    expect(draftsAfter(drafts, at, { kind: 'discard', nonce: 'none' })).toBe(drafts);
    const original = { id: 'm', author: 'me', body: 'x', sentAt: 1, revision: 0 };
    const editor = { kind: 'editor', event: { kind: 'edit', original, typed: 'x' } } as const;
    expect(draftOf(draftsAfter({}, at, editor), at).editor.kind).toBe('editing');
    expect(draftsAfter({}, at, { kind: 'editor', event: { kind: 'cancel' } })).toEqual({});
  });

  it('drops only the drafts whose conversation is gone', () => {
    expect(retainDrafts(drafts, () => true)).toBe(drafts);
    expect(Object.keys(retainDrafts(drafts, ({ channelId }) => channelId === 'd'))).toEqual(['g/d']);
  });

  it('knows which recordings of the screen went with them', () => {
    const film = { file: new File(['film'], 'Screen recording.webm'), nonce: 'f', media: { kind: 'video', milliseconds: 1_000, recorded: true } } as const;
    const before = draftsAfter(drafts, at, { kind: 'file', event: { kind: 'select', ...film } });
    expect(recordingsLost(before, retainDrafts(before, ({ channelId }) => channelId === 'd'))).toEqual([{ at, file: { kind: 'chosen', ...film } }]);
    expect(recordingsLost(before, before)).toEqual([]);
    // Someone still has a file that they chose.
    const chosen = draftsAfter(drafts, at, { kind: 'file', event: { kind: 'select', ...film, media: { ...film.media, recorded: false } } });
    expect(recordingsLost(chosen, {})).toEqual([]);
  });
});
