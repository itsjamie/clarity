import { useState } from 'react';

import type { BarNote } from '@/components/room/room-frame';
import { soundMissing } from '@/lib/media/missing-sound';

import type { PresenterSessionState } from '../session/presenter-session';
import { sharedSound } from './presenter-view';

type Shared = Pick<PresenterSessionState, 'capture' | 'audioRequested'>;

/** Says once per source that the sound it should have is missing. */
export function useMissingSound({ capture, audioRequested }: Shared): BarNote | null {
  const [read, setRead] = useState<MediaStream>();
  if (capture.kind !== 'live' || capture.stream === read || sharedSound(capture, audioRequested) !== 'missing') return null;
  return { text: soundMissing(), onDismiss: () => setRead(capture.stream) };
}
