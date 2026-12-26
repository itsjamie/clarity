import { useCallback } from 'react';
import { useNavigate } from 'react-router-dom';
import type { DirectState } from '@/generated/protocol';
import { directWith, sharedGroup } from './directs';
import { useCommand, useGroups, useGroupsSession } from './groups-context';

/** The way to a direct message with someone. Open leads to the conversation or
 * the request between you, or first asks them where you share a group. It is
 * undefined when there is no way yet. */
export function useDirect(code: string) {
  const session = useGroupsSession();
  const { roster, go, code: you } = useGroups();
  const { busy, failure, run } = useCommand();
  const direct = directWith(roster, code);
  const group = direct ? undefined : sharedGroup(roster, code);
  const show = (groupId: string) => go({ kind: 'direct', groupId });
  const ask = async (groupId: string) => {
    if (!await run({ type: 'requestDirect', groupId, code })) return;
    const created = directWith(session.getSnapshot().roster, code);
    if (created) show(created.id);
  };
  const open = code === you ? undefined : direct ? () => show(direct.id) : group ? () => void ask(group.id) : undefined;
  return { state: direct?.direct?.state, open, busy, failure };
}

/** What the button to a conversation says. */
export function directLabel(state: DirectState | undefined): string {
  return state === 'incoming' ? 'Answer request' : state === 'outgoing' ? 'Message request' : 'Message';
}

const historyKey = () => (window.history.state as { key?: string } | null)?.key;

/** The same for a control that is gone once it was used, such as a search
 * result. The app shows a failure, and Friends shows whom there is no way to. */
export function useOpenDirect() {
  const session = useGroupsSession();
  const { go } = useGroups();
  const navigate = useNavigate();
  return useCallback(async (code: string) => {
    const show = () => {
      const direct = directWith(session.getSnapshot().roster, code);
      if (direct) go({ kind: 'direct', groupId: direct.id });
      return !!direct;
    };
    if (show()) return;
    const group = sharedGroup(session.getSnapshot().roster, code);
    if (!group) return void navigate('/friends');
    const command = { type: 'requestDirect', groupId: group.id, code } as const;
    const from = historyKey();
    const outcome = await session.send(command);
    if (outcome.kind !== 'done') session.report(command, outcome);
    // Whoever went elsewhere in the meantime stays there.
    else if (historyKey() === from) show();
  }, [go, navigate, session]);
}
