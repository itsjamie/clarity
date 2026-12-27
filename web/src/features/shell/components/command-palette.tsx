import { useEffect, useId, useLayoutEffect, useReducer, useRef, type KeyboardEvent } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';

import { Avatar } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Button, IconButton } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Keys } from '@/components/ui/keys';
import { canShare } from '@/features/groups/components/call/can-share';
import { MutedState } from '@/features/groups/components/muted-state';
import { callTarget } from '@/features/groups/session/call-state';
import { useCallMedia, useChooseShare, useEnterCall, useGroups } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';
import { usePeerPresence } from '@/features/groups/session/peer-presence';
import { useOpenDirect } from '@/features/groups/session/use-direct';
import { onPhoneOrTablet } from '@/features/room-creation/sharing-problem';
import { notSharing } from '@/features/voice/share-publisher-machine';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import { touchFirst, usePhone } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { requestTheatreToggle } from '@/hooks/use-theatre-mode';
import { identityStore } from '@/lib/presence/presence-service';
import { useOpenRoom } from '@/lib/rooms/open-room';
import { keepLinkCode } from '@/lib/storage/session-storage';
import { isComposing } from '@/utils/composition';
import { isSecret, paletteItems, paletteSections, placeId, readPasted, roomsOnly, type PaletteAction, type PaletteItem, type PaletteSources, type Pasted } from '../lib/palette-items';
import { openPalette, paletteTransition, selectedIndex, type Palette } from '../lib/palette-machine';
import { useFriendRequests } from '../lib/use-friend-requests';
import { useFriends } from '../lib/use-friends';

interface CommandPaletteProps {
  /** Ready to search, or ready for a pasted link or code. */
  entry: 'search' | 'link';
  onClose: () => void;
  onCreateRoom: () => void;
  /** With a code that was pasted here. */
  onAddFriend: (code?: string) => void;
}

/** One field that finds every place, person and command. What was pasted into
 * it comes first. */
export function CommandPalette({ entry, onClose, onCreateRoom, onAddFriend }: CommandPaletteProps) {
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const { account, code: you, roster, place, places: { recent, channels }, call, nameOf, go, leaveCall } = useGroups();
  const { status: identity } = useSessionState(identityStore);
  const presenceOf = usePeerPresence();
  const stale = !useLive().roster;
  const enterCall = useEnterCall();
  const chooseShare = useChooseShare();
  const openDirect = useOpenDirect();
  const openRoom = useOpenRoom();
  const media = useCallMedia();
  const phone = usePhone();
  const { rows: friends } = useFriends();
  const requests = useFriendRequests().length;
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const active = useRef<HTMLDivElement>(null);
  const staying = useRef(false);
  const list = useId();
  const [palette, change] = useReducer(paletteTransition, entry, openPalette);
  const { query } = palette;
  const linkMode = palette.kind !== 'search';
  const nested = linkMode && entry === 'search';

  const [, page, id] = pathname.split('/');
  const room = (page === 'present' || page === 'r') && id ? { id } : undefined;
  const engine = callTarget(call) && media?.snapshot.kind === 'connected' ? media : undefined;
  const controls = engine && controlsOf(engine.snapshot);
  const sources = { you, identity, roster, recent, channels, friends, requests, nameOf, presenceOf, stale, call,
    watchOnly: onPhoneOrTablet(), ...(controls && { controls }), ...(room && { room }) };
  // Nobody and no place to find, only commands.
  const commands = !!room || roomsOnly(sources);
  const here = pathname === '/groups' ? placeId(place, roster) : undefined;
  const pasted = readPasted(query, sources, linkMode);
  const sections = pasted?.kind === 'item' ? [{ title: '', items: [pasted.item] }]
    : pasted || linkMode ? [] : paletteSections(paletteItems(sources), query, { recent, roster, ...(here && { here }) });
  const items = sections.flatMap(section => section.items);
  const selected = items[selectedIndex(palette, items)];

  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    input.current!.focus();
    return () => {
      // Closing gives focus back to what had it, unless something new takes it.
      node.close();
      // Whoever looks for the conversation that is open wants to write in it.
      if (staying.current && !touchFirst()) document.querySelector<HTMLElement>('main .composer textarea')?.focus({ preventScroll: true });
    };
  }, []);
  useEffect(() => { active.current?.scrollIntoView?.({ block: 'nearest' }); }, [selected?.id, query]);

  const run = ({ id: picked, action }: PaletteItem) => {
    if (action.kind === 'join-link') return change({ kind: 'join' });
    // These ask about the call first. Until the page opens, keep what was typed.
    if ((action.kind === 'room' || action.kind === 'device-link') && callTarget(call)) return void act(action);
    staying.current = picked === here;
    // The palette goes first, so what it opens can take focus.
    onClose();
    void act(action);
  };
  const act = (action: PaletteAction) => {
    switch (action.kind) {
      case 'create-room': return onCreateRoom();
      case 'add-friend': return onAddFriend(action.code);
      case 'invitation':
        // Guests get their profile on the page that the link itself opens.
        if (account.kind !== 'none') return go({ kind: 'invitation', code: action.code });
        keepLinkCode({ kind: 'group', code: action.code });
        return void navigate('/join');
      case 'device-link':
        keepLinkCode({ kind: 'device', code: action.code });
        return void navigate('/link');
      case 'elsewhere': return void window.open(action.url, '_blank', 'noopener');
      case 'toggle-theatre': return requestTheatreToggle();
      case 'open-groups': return go();
      case 'open-call': return go({ kind: 'call' });
      case 'share-screen': return chooseShare();
      case 'stop-sharing': return void engine?.engine.stopShare();
      case 'leave-call': return leaveCall();
      case 'mute': return engine?.engine.mute(action.on);
      case 'deafen': return engine?.engine.deafen(action.on);
      case 'place': return go(action.place);
      case 'person': return void openDirect(action.code);
      case 'voice': return enterCall(action.target);
      case 'room': return openRoom(action.url);
      case 'page': return void navigate(action.path);
    }
  };
  const back = () => {
    if (!nested) return onClose();
    change({ kind: 'back' });
    input.current?.focus();
  };
  const clear = () => {
    change({ kind: 'edit', query: '' });
    input.current?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isComposing(event.nativeEvent)) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      if (selected) run(selected);
      else if (linkMode) change({ kind: 'reject' });
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const next = items[selectedIndex(palette, items) + (event.key === 'ArrowDown' ? 1 : -1)];
      if (next) change({ kind: 'select', id: next.id });
    }
  };
  const optionId = (item: PaletteItem) => list + '/' + item.id;

  return (
    <dialog ref={dialog} className="palette" aria-label={linkMode ? 'Join with a link or code' : 'Search'} onKeyDown={event => {
      // Keep room shortcuts and Escape here. App-wide Ctrl/Cmd shortcuts
      // still work, and the browser still sends the dialog's cancel event.
      if (!event.ctrlKey && !event.metaKey) event.stopPropagation();
    }} onCancel={event => {
      event.preventDefault();
      back();
    }} onClose={event => {
      // The browser may close it on a second Esc without asking.
      if (!event.currentTarget.open) onClose();
    }} onClick={event => { if (event.target === event.currentTarget) onClose(); }}>
      <div className="palette__card">
        <div className="palette__field">
          {nested ? <IconButton icon="arrow-left" label="Back to search" shortcut="Esc" onClick={back} />
            : <Icon name={linkMode ? 'link' : 'search'} size={18} />}
          <input
            ref={input}
            type={isSecret(query, linkMode) ? 'password' : 'text'}
            role="combobox"
            aria-expanded={items.length > 0}
            aria-controls={list}
            aria-autocomplete="list"
            aria-activedescendant={selected && optionId(selected)}
            aria-describedby={items.length === 0 ? list + '-empty' : undefined}
            aria-invalid={palette.kind === 'invalid' || pasted?.kind === 'broken-link' || undefined}
            aria-label={linkMode ? 'Link or code' : 'Search'}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            enterKeyHint="go"
            placeholder={linkMode ? 'Link or code' : phone ? 'Search or paste' : commands ? 'Find a command, or paste a link' : 'Find a place or person, or paste a link or code'}
            value={query}
            onChange={event => change({ kind: 'edit', query: event.target.value })}
            onKeyDown={onKeyDown}
          />
          {query && <IconButton icon="close" label={linkMode ? 'Clear link or code' : 'Clear search'} onClick={clear} />}
          <Button variant="ghost" className="palette__cancel" onClick={onClose}>Cancel</Button>
        </div>
        {/* A press on a result leaves the focus, and a phone's keyboard, with the field. */}
        <div className="palette__list" id={list} role="listbox" aria-label="Results" onPointerDown={event => event.preventDefault()}>
          {sections.map(({ title, items: rows }) => (
            <div key={title} {...(title && { role: 'group', 'aria-label': title })}>
              {title && <div className="palette__title" aria-hidden="true">{title}</div>}
              {rows.map(item => {
                const chosen = item === selected;
                return <div key={item.id} id={optionId(item)} role="option" aria-selected={chosen} ref={chosen ? active : undefined} className="palette__item"
                  onPointerMove={event => { if (event.pointerType !== 'touch') change({ kind: 'select', id: item.id }); }}
                  onClick={() => run(item)}><Row item={item} /></div>;
              })}
            </div>
          ))}
        </div>
        {items.length === 0 && <Nothing id={list + '-empty'} palette={palette} pasted={pasted} commands={commands} />}
        {items.length > 0 && !phone && <div className="palette__keys" aria-hidden="true">
          {items.length > 1 && <span><Keys shortcut="↑ ↓" /> Move</span>}
          <span><Keys shortcut="Enter" /> Choose</span>
          <span><Keys shortcut="Esc" /> {nested ? 'Back' : 'Cancel'}</span>
        </div>}
      </div>
    </dialog>
  );
}

/** What can be done about the sound and the screen right now. */
function controlsOf({ muted, deafened, pushToTalk, sharing }: VoiceSnapshot): PaletteSources['controls'] {
  return {
    deafened,
    // Deafened keeps the microphone off, and push to talk has a key for it.
    ...(!deafened && !pushToTalk && { microphone: muted ? 'off' : 'on' }),
    ...(notSharing(sharing.kind) ? canShare() && { share: 'off' } : { share: 'on' }),
  };
}

function Row({ item: { icon, presence, live, label, context, keys, mark, muted } }: { item: PaletteItem }) {
  return <>
    <span className="palette__lead" data-live={live || undefined}>
      {presence ? <Avatar name={label} size={24} presence={presence} quiet /> : <Icon name={icon} size={18} />}
    </span>
    <span className="palette__text">
      <span className="palette__label" data-unread={!!mark || undefined}><bdi>{label}</bdi></span>
      {context && <span className="palette__context"><bdi>{context}</bdi></span>}
    </span>
    {presence === 'online' && <span className="sr-only">Online</span>}
    {keys && <Keys shortcut={keys} />}
    {mark && <Badge {...mark} />}
    {muted && <MutedState channel={muted} />}
  </>;
}

/** Why there is no result, and what to do about it. */
function Nothing({ id, palette: { kind }, pasted, commands }: { id: string; palette: Palette; pasted?: Pasted; commands: boolean }) {
  const [title, text] = pasted?.kind === 'broken-link' ? ['This link doesn’t work here', 'Some of it may be missing. Copy the whole link.']
    : pasted?.kind === 'leave-first' ? ['This doesn’t open a room', 'Leave this room first. Then paste it again.']
    : pasted?.kind === 'own-code' ? ['That’s your own friend code', 'Send it to a friend, so that they can add you.']
    : kind === 'invalid' ? ['That isn’t a whole link or code', 'Copy all of it, and paste it here.']
    : kind === 'link' ? ['Join with a link or code', 'Paste what a friend sent you.']
    : ['Nothing matches', commands ? 'Look for a command or a setting by its name.' : 'Look for a group, a channel, a person or a setting by its name.'];
  return <div id={id} className="palette__empty" role={pasted || kind === 'invalid' ? 'alert' : 'status'}><strong>{title}</strong><p>{text}</p></div>;
}
