import { playTestSound } from './test-sound';

const notes: { onended?: () => void; start: ReturnType<typeof vi.fn> }[] = [];
const close = vi.fn(() => Promise.resolve());
const setSinkId = vi.fn<(id: string) => Promise<void>>();
const play = vi.fn<() => Promise<void>>();
const dispatch = vi.fn();
const ticket = Symbol();

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  notes.length = 0;
  setSinkId.mockResolvedValue();
  play.mockResolvedValue();
  const ramp = { setValueAtTime: vi.fn(), linearRampToValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() };
  vi.stubGlobal('AudioContext', class {
    currentTime = 0;
    close = close;
    resume() { return Promise.resolve(); }
    createMediaStreamDestination() { return { stream: {} }; }
    createGain() { return { gain: ramp, connect: vi.fn() }; }
    createOscillator() {
      const note = { frequency: { value: 0 }, connect: (next: unknown) => next, start: vi.fn(), stop: vi.fn() };
      notes.push(note);
      return note;
    }
  });
  vi.stubGlobal('Audio', class { setSinkId = setSinkId; play = play; });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('test sound', () => {
  it('plays through the chosen speakers and ends with its last note', async () => {
    playTestSound(ticket, 'headset', dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(setSinkId).toHaveBeenCalledExactlyOnceWith('headset');
    expect(notes).toHaveLength(2);
    expect(dispatch).not.toHaveBeenCalled();
    notes[1]!.onended?.();
    expect(dispatch).toHaveBeenCalledExactlyOnceWith({ kind: 'ended', ticket });
    expect(close).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(dispatch).toHaveBeenCalledOnce();
  });

  it('leaves the choice to the system without one', async () => {
    playTestSound(ticket, '', dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(setSinkId).not.toHaveBeenCalled();
    expect(notes).toHaveLength(2);
  });

  it('fails when the speakers are gone or nothing plays', async () => {
    setSinkId.mockRejectedValueOnce(new DOMException('Gone', 'NotFoundError'));
    playTestSound(ticket, 'gone', dispatch);
    await vi.advanceTimersByTimeAsync(0);
    expect(dispatch).toHaveBeenLastCalledWith({ kind: 'failed', ticket });
    play.mockReturnValueOnce(new Promise(() => {}));
    playTestSound(ticket, '', dispatch);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(dispatch).toHaveBeenCalledTimes(2);
    expect(close).toHaveBeenCalledTimes(2);
  });

  it('says nothing once the page is gone', async () => {
    const stop = playTestSound(ticket, '', dispatch);
    stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(notes).toHaveLength(0);
    expect(close).toHaveBeenCalledOnce();
    expect(dispatch).not.toHaveBeenCalled();
  });
});
