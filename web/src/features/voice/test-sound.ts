import type { SoundTestEvent } from './sound-test-machine';

const notes = [523.25, 783.99];

/** Two soft notes through the chosen speakers. Leaving ends them early. */
export function playTestSound(ticket: symbol, output: string, dispatch: (event: SoundTestEvent) => void) {
  const controller = new AbortController();
  const { signal } = controller;
  const finish = (kind: 'ended' | 'failed') => {
    if (signal.aborted) return;
    controller.abort();
    dispatch({ kind, ticket });
  };
  const timeout = window.setTimeout(() => finish('failed'), 5_000);
  signal.addEventListener('abort', () => window.clearTimeout(timeout));

  async function play() {
    const context = new AudioContext();
    signal.addEventListener('abort', () => { void context.close().catch(() => undefined); });
    // Only an element can choose its speakers in every browser that lets anyone choose.
    const route = context.createMediaStreamDestination();
    const speakers = new Audio();
    speakers.srcObject = route.stream;
    if (output) await speakers.setSinkId(output);
    await Promise.all([context.resume(), speakers.play()]);
    if (signal.aborted) return;
    notes.forEach((pitch, index) => {
      const start = context.currentTime + 0.1 + index * 0.22;
      const note = context.createOscillator();
      const volume = context.createGain();
      note.frequency.value = pitch;
      volume.gain.setValueAtTime(0, start);
      volume.gain.linearRampToValueAtTime(0.2, start + 0.02);
      volume.gain.exponentialRampToValueAtTime(0.001, start + 0.8);
      note.connect(volume).connect(route);
      note.start(start);
      note.stop(start + 0.8);
      if (index === notes.length - 1) note.onended = () => finish('ended');
    });
  }
  void play().catch(() => finish('failed'));
  return () => controller.abort();
}
