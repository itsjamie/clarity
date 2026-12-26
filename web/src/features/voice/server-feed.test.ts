import type { Room } from 'livekit-client';
import { describe, expect, it, vi } from 'vitest';
import { ServerFeed } from './server-feed';

const idle = { kind: 'announced', id: 'first', paused: false } as const;
const watch = { kind: 'sending', id: 'first' } as const;

function setup() {
  const clone = { stop: vi.fn() } as unknown as MediaStreamTrack;
  const original = { stop: vi.fn(), clone: vi.fn(() => clone) } as unknown as MediaStreamTrack;
  let active = true;
  const sender = {
    track: clone as MediaStreamTrack | null,
    getParameters: vi.fn(() => ({ encodings: [{ active }] })),
    setParameters: vi.fn((options: RTCRtpSendParameters) => {
      active = options.encodings[0]?.active !== false;
      return Promise.resolve();
    }),
    replaceTrack: vi.fn(async (next: MediaStreamTrack | null) => {
      // The browser updates track when the replacement settles.
      await Promise.resolve();
      sender.track = next;
    }),
  };
  const videoTrack = { sender, replaceTrack: vi.fn((next: MediaStreamTrack) => {
    // The SDK reattaches even if the sender was detached at the time.
    expect(active).toBe(false);
    return sender.replaceTrack(next);
  }) };
  const publication = { videoTrack, mute: vi.fn(async () => {}), unmute: vi.fn(async () => {}) };
  const observers = new Set<(sender: typeof publication.videoTrack.sender) => void>();
  const localParticipant = {
    on: (_: string, listener: (sender: typeof publication.videoTrack.sender) => void) => observers.add(listener),
    off: (_: string, listener: (sender: typeof publication.videoTrack.sender) => void) => observers.delete(listener),
    publishTrack: vi.fn(() => {
      observers.forEach(notify => notify(sender));
      return Promise.resolve(publication);
    }),
    unpublishTrack: vi.fn(async () => {}),
  };
  const failure = vi.fn();
  const feed = new ServerFeed({ localParticipant } as unknown as Room, failure);
  return { feed, failure, localParticipant, original, clone, sender, publication, observers };
}

describe('server screen publication', () => {
  it('detaches before negotiation and a quick Stop wins even before Watch settles', async () => {
    const { feed, localParticipant, original, clone, sender, observers } = setup();
    feed.set(original, { simulcast: true }, idle);
    await vi.waitFor(() => expect(sender.track).toBeNull());
    expect(localParticipant.publishTrack).toHaveBeenCalledWith(clone,
      expect.objectContaining({ simulcast: false, name: 'clarity-screen-first' }));
    expect(observers.size).toBe(0);
    feed.set(original, {}, watch);
    feed.set(original, {}, idle);
    expect(sender.replaceTrack).toHaveBeenLastCalledWith(null);
    await Promise.resolve();
    expect(sender.track).toBeNull();
    feed.set(original, {}, watch);
    await Promise.resolve();
    expect(sender.track).toBe(clone);
    expect(localParticipant.publishTrack).toHaveBeenCalledOnce();
    feed.set();
    expect(clone.stop).toHaveBeenCalledOnce();
    expect(original.stop).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(localParticipant.unpublishTrack).toHaveBeenCalledWith(clone, false));
  });

  it('withdraws a pending publication immediately and ignores its late failure', async () => {
    const { feed, localParticipant, original, clone, observers, failure } = setup();
    let reject!: () => void;
    localParticipant.publishTrack.mockImplementationOnce(() => new Promise((_, fail) => { reject = () => fail(new Error()); }));
    feed.set(original, {}, watch);
    await vi.waitFor(() => expect(observers.size).toBe(1));
    feed.set(original, {}, { kind: 'off' });
    expect(clone.stop).toHaveBeenCalledOnce();
    reject();
    await vi.waitFor(() => expect(observers.size).toBe(0));
    expect(failure).not.toHaveBeenCalled();
    expect(original.stop).not.toHaveBeenCalled();
  });

  it('stops the server copy if publishing fails after creating a sender', async () => {
    const { feed, localParticipant, original, clone, observers, failure, sender } = setup();
    localParticipant.publishTrack.mockImplementationOnce(() => {
      observers.forEach(notify => notify(sender));
      return Promise.reject(new Error('negotiation failed'));
    });
    feed.set(original, {}, watch);
    await vi.waitFor(() => expect(failure).toHaveBeenCalledOnce());
    expect(observers.size).toBe(0);
    expect(clone.stop).toHaveBeenCalledOnce();
    expect(original.stop).not.toHaveBeenCalled();
  });

  it('changing an idle source retains the screen ID without reactivating the encoder', async () => {
    const { feed, original, clone, localParticipant, sender, publication } = setup();
    feed.set(original, {}, idle);
    await vi.waitFor(() => expect(sender.getParameters().encodings[0]?.active).toBe(false));
    const replacement = setup();
    feed.set(replacement.original, {}, idle);
    await vi.waitFor(() => expect(publication.videoTrack.replaceTrack).toHaveBeenCalledWith(replacement.clone, true));
    expect(clone.stop).toHaveBeenCalledOnce();
    expect(sender.track).toBeNull();
    expect(sender.getParameters().encodings[0]?.active).toBe(false);
    expect(localParticipant.unpublishTrack).not.toHaveBeenCalled();
    feed.set(replacement.original, {}, watch);
    await vi.waitFor(() => expect(sender.getParameters().encodings[0]?.active).toBe(true));
    expect(sender.track).toBe(replacement.clone);
    expect(localParticipant.publishTrack).toHaveBeenCalledOnce();
  });

  it('retains a paused announcement and fails closed if detaching fails', async () => {
    const { feed, original, clone, sender, publication, failure } = setup();
    feed.set(original, {}, watch);
    await vi.waitFor(() => expect(publication.unmute).toHaveBeenCalled());
    feed.set(original, {}, { ...idle, paused: true });
    await vi.waitFor(() => expect(sender.track).toBeNull());
    expect(publication.mute).toHaveBeenCalledOnce();
    feed.set(original, {}, watch);
    await vi.waitFor(() => expect(sender.track).toBe(clone));
    sender.replaceTrack.mockRejectedValueOnce(new Error());
    feed.set(original, {}, idle);
    await vi.waitFor(() => expect(failure).toHaveBeenCalledOnce());
    expect(clone.stop).toHaveBeenCalledOnce();
    expect(original.stop).not.toHaveBeenCalled();
  });
});
