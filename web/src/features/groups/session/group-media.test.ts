import { GroupMedia } from './group-media';

const engine = '@/features/voice/voice-engine';
const grant = (media: GroupMedia, update = vi.fn()) => {
  media.start('ws://server/voice', 'token', update, undefined, false, { kind: 'peers', ticket: 'peer' });
  return update;
};

beforeEach(() => { vi.resetModules(); });
afterEach(() => { vi.doUnmock(engine); });

describe('the sound of a call', () => {
  it('says that the page is out of date when the server no longer has its code', async () => {
    vi.doMock(engine, () => { throw new Error('Failed to fetch dynamically imported module'); });
    const media = new GroupMedia();
    const update = grant(media);
    await vi.waitFor(() => { expect(update).toHaveBeenCalledExactlyOnceWith('outdated'); });
    expect(media.getSnapshot()).toBeNull();
  });

  it('says nothing about a call that was left meanwhile', async () => {
    let missing: (reason: Error) => void = () => undefined;
    vi.doMock(engine, () => new Promise((_, reject) => { missing = reject; }));
    const media = new GroupMedia();
    const update = grant(media);
    await vi.waitFor(() => { expect(missing.length).toBe(1); });
    media.stop();
    missing(new Error('gone'));
    await new Promise(resolve => { setTimeout(resolve, 20); });
    expect(update).not.toHaveBeenCalled();
  });
});
