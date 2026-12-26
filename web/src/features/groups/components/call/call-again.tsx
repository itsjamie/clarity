import { Button } from '@/components/ui/button';
import { callEnds } from '../../session/errors';
import { useEnterCall, useGroups } from '../../session/groups-context';
import type { CallEnd } from '../../session/voice-session-machine';

/** Joins a call once more that ended by itself, or gets the page that can. */
export function CallAgain({ reason, size, variant }: { reason: CallEnd } & Pick<Parameters<typeof Button>[0], 'size' | 'variant'>) {
  const { again } = useGroups();
  const enterCall = useEnterCall();
  return again && <Button size={size} variant={variant} onClick={() => {
    if (reason === 'outdated') window.location.reload();
    else enterCall(again);
  }}>{callEnds[reason].retry}</Button>;
}
