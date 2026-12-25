import { useLive } from '@/features/groups/session/live-context';
import { useSessionState } from '@/hooks/use-session-state';
import { openRequests } from '@/lib/identity/dismissed-requests';
import { contactsStore, dismissedRequestsStore } from '@/lib/presence/presence-service';

/** Codes of people who added you and wait for an answer. */
export function useFriendRequests() {
  const { contacts } = useSessionState(contactsStore);
  const { presence } = useLive();
  const { codes } = useSessionState(dismissedRequestsStore);
  return openRequests(presence?.requests ?? [], contacts, codes);
}
