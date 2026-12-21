import { measureMicrophone } from './mic-test';

describe('microphone test audio graph', () => {
  function setup() {
    vi.useFakeTimers();
    const close = vi.fn().mockResolvedValue(undefined);
    const connect = vi.fn();
    const analyser = { fftSize: 128, getFloatTimeDomainData: (samples: Float32Array) => samples.fill(0.1) };
    vi.stubGlobal('AudioContext', class {
      resume() { return Promise.resolve(); }
      close = close;
      createMediaStreamSource() { return { connect }; }
      createAnalyser() { return analyser; }
    });
    const track = Object.assign(new EventTarget(), { stop: vi.fn(), readyState: 'live' });
    const stream = { getTracks: () => [track], getAudioTracks: () => [track] };
    const getUserMedia = vi.fn().mockResolvedValue(stream);
    vi.stubGlobal('navigator', { mediaDevices: { getUserMedia } });
    const dispatch = vi.fn();
    const ticket = Symbol();
    const start = () => measureMicrophone(ticket, { noiseSuppression: true }, dispatch);
    return { close, connect, analyser, track, stream, getUserMedia, dispatch, ticket, start };
  }

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('connects only to an analyser and stops capture after ten seconds', async () => {
    const { start, dispatch, getUserMedia, ticket, connect, analyser, close, track } = setup();
    const dispose = start();
    await vi.advanceTimersByTimeAsync(0);
    expect(getUserMedia).toHaveBeenCalledWith({ audio: { noiseSuppression: true }, video: false });
    expect(connect).toHaveBeenCalledExactlyOnceWith(analyser);
    expect(dispatch).toHaveBeenLastCalledWith({ kind: 'level', ticket, level: 67 });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(dispatch).toHaveBeenLastCalledWith({ kind: 'stop', ticket });
    dispose();
    expect(close).toHaveBeenCalledOnce();
    expect(track.stop).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each(['cancel', 'timeout'])('discards grants after %s', async mode => {
    const { start, dispatch, getUserMedia, stream, track, connect, close, ticket } = setup();
    let grant!: () => void;
    getUserMedia.mockReturnValue(new Promise(resolve => { grant = () => resolve(stream); }));
    const dispose = start();
    if (mode === 'timeout') await vi.advanceTimersByTimeAsync(20_000);
    dispose();
    grant();
    await vi.advanceTimersByTimeAsync(0);
    expect(connect).not.toHaveBeenCalled();
    expect(track.stop).toHaveBeenCalledOnce();
    expect(close).toHaveBeenCalledOnce();
    if (mode === 'timeout') expect(dispatch).toHaveBeenCalledExactlyOnceWith({ kind: 'failed', ticket });
    else expect(dispatch).not.toHaveBeenCalled();
  });

  it.each(['denied', 'ended', 'pagehide'])('closes local audio on %s', async mode => {
    const { start, dispatch, getUserMedia, track, close, ticket } = setup();
    if (mode === 'denied') getUserMedia.mockRejectedValueOnce(new Error());
    start();
    await vi.advanceTimersByTimeAsync(0);
    if (mode === 'ended') track.dispatchEvent(new Event('ended'));
    if (mode === 'pagehide') window.dispatchEvent(new Event('pagehide'));
    expect(dispatch).toHaveBeenLastCalledWith({ kind: mode === 'pagehide' ? 'stop' : 'failed', ticket });
    expect(close).toHaveBeenCalledOnce();
    if (mode !== 'denied') expect(track.stop).toHaveBeenCalledOnce();
  });
});
