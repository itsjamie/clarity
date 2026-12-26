import { useNavigate, useOutletContext } from 'react-router-dom';
import { useGroups } from '@/features/groups/session/groups-context';
import type { RootOutletContext } from './root-route';

/** Where a room leads when it is over: the conversation it was opened from, or
 * Home. The place stayed in memory, and groups checks it again on arrival. */
export function useRoomReturn() {
  const { fromGroups } = useOutletContext<RootOutletContext>();
  const { place, go } = useGroups();
  const navigate = useNavigate();
  const returning = fromGroups && (place.kind === 'conversation' || place.kind === 'direct');
  return {
    label: returning ? 'Back to conversation' : 'Back to Home',
    go: () => {
      if (returning) go(place);
      else void navigate('/');
    },
  };
}
