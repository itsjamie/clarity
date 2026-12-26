import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { SharedName } from '@/generated/protocol';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore, identityStore } from '@/lib/presence/presence-service';
import { sameConversation, type Conversation } from './channel-machine';
import { CommandControl } from './command-control';
import { resolveNames, type Names } from '../names';
import { callStatus } from './call-state';
import { draftOf } from './drafts-machine';
import type { LocalCommand } from './groups-machine';
import type { GroupsSession } from './groups-session';
import { ReactionControl } from './reaction-control';
import { useLive } from './live-context';
import { alreadySelected, type Place } from './place-machine';
import type { VoiceTarget } from './voice-session-machine';

export const GroupsContext = createContext<GroupsSession | null>(null);

/** The session behind `useGroups`, for its actions. Its methods never change,
 * and calling them does not make a component follow every update. */
export function useGroupsSession(): GroupsSession {
  const session = useContext(GroupsContext);
  if (!session) throw new Error('GroupsProvider is missing.');
  return session;
}

function useView() {
  const session = useGroupsSession();
  return useSyncExternalStore(session.subscribe, session.getSnapshot);
}

/** What a history entry of /groups holds: the number of a visit, and whether a
 * phone shows the list at that point. It names no group. */
interface Entry { visit?: number; list?: boolean }

export function entryOf(state: unknown): Entry {
  if (typeof state !== 'object' || !state) return {};
  const { visit, list } = state as Record<string, unknown>;
  return { ...(typeof visit === 'number' && { visit }), ...(list === true && { list }) };
}

const nobody: SharedName[] = [];

/** What to call people. Everything that names a person asks here. */
export function useNames(): Names {
  const { contacts } = useSessionState(contactsStore);
  const { displayName } = useSessionState(identityStore);
  const { account, roster, notice } = useView();
  const { presence: { names: asking = nobody } = {} } = useLive();
  const code = 'code' in account ? account.code : '';
  const blocked = notice.kind === 'blocks' ? notice.names : nobody;
  return useMemo(() => resolveNames(contacts, roster, { code, name: displayName ?? '' }, [...asking, ...blocked]),
    [asking, blocked, code, contacts, displayName, roster]);
}

/** Groups for a component: the state on screen, and what the user can do. */
export function useGroups() {
  const session = useGroupsSession();
  const view = useView();
  const names = useNames();
  const navigate = useNavigate();
  const level = entryOf(useLocation().state).list === true;

  /** Opens a place of groups, or the default one. List stops a phone at the
   * list that leads there, if there is one. With 'under' it goes on from that
   * list at once, so Back returns to it. Replace takes the place of the current
   * page in the browser history. */
  const go = useCallback((place?: Place, { list = false, replace = false }: { list?: boolean | 'under'; replace?: boolean } = {}) => {
    // The address is ahead of what React shows while it renders another page.
    if (place && window.location.pathname === '/groups' && list === level && alreadySelected(session.getSnapshot().places, place)) return;
    const visit = session.go(place);
    const stops = list && session.getSnapshot().places.place.kind !== 'add';
    const opened = navigate('/groups', { replace, state: { visit, ...(stops && { list: true }) } satisfies Entry });
    if (stops && list === 'under') void Promise.resolve(opened).then(() => navigate('/groups', { state: { visit: session.go(place) } satisfies Entry }));
  }, [level, navigate, session]);

  return useMemo(() => {
    const { places: { place }, account, connection, known, roster } = view;
    return {
      ...view, ...names, go, place,
      group: roster.find(group => group.id === view.groupId),
      /** The friend code this account acts as. Empty until it is known. */
      code: 'code' in account ? account.code : '',
      /** There is nothing to show, for a reason that no waiting changes. `GroupsNeeded` says it. */
      unavailable: !known && (account.kind === 'invalid' || connection.kind === 'failed'),
      send: session.send, retry: session.retry, join: session.join, leaveCall: session.leaveCall,
    };
  }, [go, names, session, view]);
}

/** The microphone, speakers and shared screens of the call, while there is one.
 * It changes with every word someone says, so only the call itself follows it. */
export function useCallMedia() {
  return useSessionState(useGroupsSession().media);
}

/** The call in one word, the same for everything that shows it. It changes only
 * with that word, not with every word someone says. */
export function useCallStatus() {
  const { media } = useGroupsSession();
  const { call } = useView();
  const path = useSyncExternalStore(listener => media.subscribe(listener), () => {
    const sound = media.getSnapshot()?.snapshot;
    return sound?.kind === 'connected' ? sound.path : undefined;
  });
  return callStatus(call, path);
}

/** Commands of one control: whether one is running, and why it failed. */
export function useCommand() {
  const session = useGroupsSession();
  const [control] = useState(() => new CommandControl(session));
  const view = useSyncExternalStore(control.subscribe, control.getSnapshot);
  return { ...view, run: control.run, clear: control.clear };
}

/** What someone does with the reactions of one message. */
export function useReactions() {
  const session = useGroupsSession();
  const [control] = useState(() => new ReactionControl(session));
  const view = useSyncExternalStore(control.subscribe, control.getSnapshot);
  return { ...view, press: control.press, clear: control.clear };
}

/** Sends a command for a state machine that waits for its outcome. If the
 * control is gone by then, nobody waits, and the app hears of it instead. */
export function useSend() {
  const session = useGroupsSession();
  const here = useRef(false);
  useEffect(() => {
    here.current = true;
    return () => { here.current = false; };
  }, []);
  return useCallback(async (command: LocalCommand) => {
    const outcome = await session.send(command);
    if (here.current) return outcome;
    session.report(command, outcome);
    return undefined;
  }, [session]);
}

/** How far a file is that goes up under this nonce, or comes down with this
 * message, in percent. */
export function useProgress(id: string) {
  const { progress } = useGroupsSession();
  return useSyncExternalStore(progress.subscribe, () => progress.get(id));
}

const closed = { kind: 'closed' } as const;

/** Shows one conversation: its messages, and what was typed here before. Only
 * the pane that shows it calls this, because that is also what opens it. */
export function useConversation({ groupId, channelId }: Conversation) {
  const session = useGroupsSession();
  const { chat } = useView();
  const at = useMemo(() => ({ groupId, channelId }), [groupId, channelId]);
  useLayoutEffect(() => session.attend(at), [session, at]);
  const draft = useDraft(at);
  // Never the messages of the conversation that was here before.
  return { at, chat: chat.kind !== 'closed' && sameConversation(chat.query, at) ? chat : closed, draft };
}

/** What was typed in a conversation and not sent yet. */
export function useDraft(at: Conversation) {
  const session = useGroupsSession();
  return useSyncExternalStore(session.subscribe, () => draftOf(session.getDrafts(), at));
}

/** Whether members are listed beside a conversation where there is room for
 * it. Remembered while the app runs. */
export const MembersBeside = createContext<[boolean, (shown: boolean) => void]>([true, () => undefined]);

/** The emoji that stand beside a message under the pointer, and what changes
 * them. This browser keeps them. */
export const QuickReactions = createContext<readonly [readonly string[], (chosen: string[]) => void]>([[], () => undefined]);

/** Joins a voice channel and shows its call. While a screen is shared, it asks
 * before switching. `CallProvider` provides it. */
export const EnterCall = createContext<(target: VoiceTarget) => void>(() => undefined);
export const useEnterCall = () => useContext(EnterCall);

/** Asks what to share in the current call. `CallProvider` provides it. */
export const ChooseShare = createContext<() => void>(() => undefined);
export const useChooseShare = () => useContext(ChooseShare);

/** Shows the devices and choices of the current call. `CallProvider` provides it. */
export const ShowAudioSettings = createContext<() => void>(() => undefined);
export const useShowAudioSettings = () => useContext(ShowAudioSettings);
