import { afterEach, expect, it, vi } from 'vitest';

afterEach(() => vi.unstubAllGlobals());

it('tracks independent quiet runs through reads and discards calibration on reset', async () => {
  const postMessage = vi.fn();
  const port = { postMessage, onmessage: vi.fn<(event: { data: string }) => void>() };
  vi.stubGlobal('sampleRate', 48000);
  vi.stubGlobal('AudioWorkletProcessor', class { port = port; });
  type Processor = new (options: { numberOfInputs: number }) => {
    process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
  };
  const register = vi.fn<(_name: string, processor: Processor) => void>();
  vi.stubGlobal('registerProcessor', register);
  const [load] = Object.values(import.meta.glob('../../scripts/voice-gaps.mjs'));
  await load!();
  const [, Meter] = register.mock.calls[0]!;
  const meter = new Meter({ numberOfInputs: 2 });
  const quiet = [new Float32Array(128).fill(0.0001)];
  const loud = [new Float32Array(128).fill(0.01)];
  const render = (first: Float32Array[], second: Float32Array[]) => {
    for (let i = 0; i < 15; i++) meter.process([first, second], [quiet]);
  };
  render(quiet, loud);
  port.onmessage({ data: 'read' });
  expect(postMessage).toHaveBeenLastCalledWith({ elapsed: 0.04, gaps: [40, 0] });
  render([], quiet);
  render(loud, quiet);
  render(quiet, quiet);
  port.onmessage({ data: 'reset' });
  expect(postMessage).toHaveBeenLastCalledWith({ elapsed: 0.12, gaps: [80, 120] });
  render(quiet, loud);
  port.onmessage({ data: 'read' });
  expect(postMessage).toHaveBeenLastCalledWith({ elapsed: 0.04, gaps: [40, 0] });
});
