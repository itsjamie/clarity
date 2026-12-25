import { act, renderHook } from '@testing-library/react';

import { soundHint } from '@/lib/media/missing-sound';

import type { Capture } from '../session/capture-machine';
import { useMissingSound } from './use-missing-sound';

const live = (hasAudio: boolean): Capture => ({
  kind: 'live',
  stream: { hasAudio } as unknown as MediaStream,
  settings: { contentHint: 'text', hasAudio, requested: { mode: 'text', resolution: '1440p' } },
  sourceChange: null,
});

describe('the sentence about missing sound', () => {
  it('shows once per source, and only while sound is wanted', () => {
    const { result, rerender } = renderHook(useMissingSound, { initialProps: { capture: live(false), audioRequested: true } });
    expect(result.current?.text).toBe('Shared without sound. Change the source, and turn on sound in the browser as well.');
    act(() => result.current?.onDismiss());
    expect(result.current).toBeNull();
    // Another source may bring some, and says so when it does not.
    rerender({ capture: live(true), audioRequested: true });
    expect(result.current).toBeNull();
    const next = live(false);
    rerender({ capture: next, audioRequested: true });
    expect(result.current).not.toBeNull();
    rerender({ capture: next, audioRequested: false });
    expect(result.current).toBeNull();
    rerender({ capture: next, audioRequested: true });
    expect(result.current).not.toBeNull();
    act(() => result.current?.onDismiss());
    rerender({ capture: { ...next }, audioRequested: true });
    expect(result.current).toBeNull();
    rerender({ capture: { kind: 'paused', by: 'you' }, audioRequested: true });
    expect(result.current).toBeNull();
  });

  it('gives no advice that a browser without shared sound cannot follow', () => {
    vi.stubGlobal('navigator', { mediaDevices: { getSupportedConstraints: () => ({ width: true }) } });
    const { result } = renderHook(useMissingSound, { initialProps: { capture: live(false), audioRequested: true } });
    expect(result.current?.text).toBe('Shared without sound. This browser can’t share any.');
    expect(soundHint()).toBe('This browser can’t share any.');
    vi.unstubAllGlobals();
  });
});
