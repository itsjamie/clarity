import type { MicTestEvent } from './mic-test-machine';

/** The audio graph ends at an analyser. No playback or network sink. */
export function measureMicrophone(
  ticket: symbol, constraints: MediaTrackConstraints, dispatch: (event: MicTestEvent) => void,
) {
  const controller = new AbortController();
  const { signal } = controller;
  const finish = (kind: 'stop' | 'failed') => {
    if (signal.aborted) return;
    controller.abort();
    dispatch({ kind, ticket });
  };
  const stop = () => finish('stop');
  const fail = () => finish('failed');
  window.addEventListener('pagehide', stop, { signal });
  document.addEventListener('visibilitychange', () => { if (document.hidden) stop(); }, { signal });
  let timeout = window.setTimeout(fail, 20_000);
  signal.addEventListener('abort', () => window.clearTimeout(timeout));

  async function open() {
    if (document.hidden) return stop();
    const context = new AudioContext();
    signal.addEventListener('abort', () => { void context.close().catch(() => undefined); });
    const running = context.resume();
    void running.catch(fail);
    const stream = await navigator.mediaDevices.getUserMedia({ audio: constraints, video: false });
    const release = () => stream.getTracks().forEach(track => track.stop());
    if (signal.aborted) return release();
    signal.addEventListener('abort', release);
    const [track] = stream.getAudioTracks();
    if (!track || track.readyState === 'ended') return fail();
    track.addEventListener('ended', fail, { signal });
    await running;
    if (signal.aborted) return;
    const analyser = context.createAnalyser();
    context.createMediaStreamSource(stream).connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    const sample = () => {
      if (signal.aborted) return;
      analyser.getFloatTimeDomainData(samples);
      const power = samples.reduce((sum, value) => sum + value * value, 0) / samples.length;
      // Map -60 dBFS through full scale to a percentage for a speech meter.
      const level = Math.round(100 * Math.max(0, Math.min(1, 1 + Math.log10(power) / 6)));
      dispatch({ kind: 'level', ticket, level });
    };
    window.clearTimeout(timeout);
    timeout = window.setTimeout(stop, 10_000);
    const interval = window.setInterval(sample, 100);
    signal.addEventListener('abort', () => window.clearInterval(interval));
    sample();
  }
  void open().catch(fail);
  return () => controller.abort();
}
