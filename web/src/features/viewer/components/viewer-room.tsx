import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';

import { BarButton } from '@/components/room/bar-button';
import { RoomChat } from '@/components/room/room-chat';
import { RoomFrame } from '@/components/room/room-frame';
import { RoomMeta, TimeLeft } from '@/components/room/room-meta';
import { StageMessage } from '@/components/room/stage-message';
import { isTyping } from '@/components/room/typing';
import { useRoomView } from '@/components/room/use-room-view';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { useBitrateHistory } from '@/hooks/use-bitrate-history';
import { usePageTitle } from '@/hooks/use-page-title';
import { useSessionState } from '@/hooks/use-session-state';

import { draftDisplayName } from '../session/name-editor-machine';
import type { ViewerEndReason, ViewerPhase } from '../session/viewer-machine';
import { ViewerSession } from '../session/viewer-session';
import { FIT, framingTransition } from './framing-machine';
import { JoinForm } from './join-form';
import { usePicture } from './use-picture';
import { usePictureInPicture } from './use-picture-in-picture';
import { PictureControls } from './viewer-bar';
import { ViewerPeople } from './viewer-people';
import { ViewerPicture } from './viewer-picture';
import { ViewerStats } from './viewer-stats';
import { isLive, quietTitle, viewerView, type StageActionKind, type StageMessage as Message } from './viewer-view';
import { YourName } from './your-name';

interface ViewerRoomProps {
  roomId: string;
  viewerSecret: string;
  /** The link lets anyone in, so there is nothing to ask first. */
  autoJoin: boolean;
  /** What you call the person whose room it is, when this browser knows them. */
  host: string | null;
  /** Opens your conversation with the host, when there is one. */
  onMessageHost?: (() => void) | undefined;
  /** The name and friend code this browser goes by, or nothing for a guest. */
  you: { name: string; friendCode: string | null };
  /** Where leaving goes. */
  destination: { label: string; go: () => void };
}

/** How this viewer came in: not yet, or with a name. */
type Entry = { kind: 'ask' } | { kind: 'join'; name: string | null };

/**
 * The page behind an invite link. Asking again after a refusal starts over with a new session.
 *
 * A link says nothing about who made it, so opening one gives your name to nobody. A friend knows
 * you, and would wonder who the guest is.
 */
export function ViewerRoom(props: ViewerRoomProps) {
  const [entry, setEntry] = useState<Entry & { attempt: number }>(() => ({
    ...(props.autoJoin
      ? { kind: 'join', name: props.host ? draftDisplayName(props.you.name) : null }
      : { kind: 'ask' }),
    attempt: 0,
  }));
  return (
    <ViewerVisit
      key={entry.attempt}
      {...props}
      entry={entry}
      onAgain={(name) => setEntry({ kind: 'join', name, attempt: entry.attempt + 1 })}
    />
  );
}

interface ViewerVisitProps extends ViewerRoomProps {
  entry: Entry;
  onAgain: (name: string | null) => void;
}

const JOINING: ViewerPhase = { kind: 'joining', retrying: false, friendsOnly: false };

/** One session from joining to its end. */
function ViewerVisit({ roomId, viewerSecret, host, onMessageHost, you, destination, entry, onAgain }: ViewerVisitProps) {
  const session = useMemo(() => new ViewerSession(roomId, viewerSecret), [roomId, viewerSecret]);
  const state = useSessionState(session);
  useEffect(() => {
    if (entry.kind === 'join') session.requestAccess(entry.name);
    return () => session.disconnect();
  }, [entry, session]);

  // Before the first effect, and while the page closes, the session itself is idle.
  const phase = state.phase.kind === 'idle' && entry.kind === 'join' ? JOINING : state.phase;
  const inside = phase.kind === 'admitted';
  const video = useRef<HTMLVideoElement>(null);
  const floating = usePictureInPicture(video, inside);
  const live = inside && phase.sharing === 'live';
  const shared = usePicture(
    video,
    state.stream,
    inside && !live && floating.shown ? quietTitle(phase, host) : null,
    inside,
    live,
    useCallback((stream: MediaStream) => session.receivedFrame(stream), [session]),
  );
  const { picture } = shared;
  const size = picture.kind === 'showing' ? picture : null;
  const view = viewerView(phase, picture.kind, host);
  const watching = view.kind === 'picture';
  const room = useRoomView({ chat: session.chat, inside, picture: watching });
  const [framing, sendFraming] = useReducer(framingTransition, FIT);
  const [pointing, setPointing] = useState(false);
  const samples = useBitrateHistory(state.metrics?.bitrate, roomId);
  useFitShortcut(watching, useCallback(() => sendFraming({ kind: 'chosen', mode: 'fit' }), []));

  const title = host ? `${host}’s room` : inside ? 'Shared room' : 'Clarity Share';
  usePageTitle(host || inside ? title : 'Shared room');

  const act: Record<Exclude<StageActionKind, 'copy-friend-code'>, () => void> = {
    cancel: destination.go,
    watch: shared.watch,
    reconnect: () => session.requestReconnect(),
    rejoin: () => onAgain(state.displayName ?? (entry.kind === 'join' ? entry.name : null)),
    reload: () => window.location.reload(),
    'set-up': useSetUp(),
  };
  const filled = room.stage === 'fullscreen';
  return (
    <RoomFrame
      view={room}
      title={title}
      meta={inside && (
        <RoomMeta live={isLive(view)}>
          {state.room && <TimeLeft until={state.room.expiresAt} />}
        </RoomMeta>
      )}
      notices={view.kind === 'picture' && view.trouble && <Banner tone="warning">{view.trouble}</Banner>}
      picture={watching ? size : null}
      bar={inside ? {
        label: 'Viewing controls',
        // Taps place markers instead of bringing the controls back. Keep the way to turn it off.
        pinned: pointing,
        start: watching && (
          <PictureControls
            sound={shared.sound}
            onSound={shared.changeSound}
            framing={framing}
            onFraming={sendFraming}
            pointing={pointing}
            onPointing={setPointing}
          />
        ),
        end: (
          <>
            {(watching || floating.shown) && !filled && floating.toggle && (
              <IconButton
                icon="popout"
                label={floating.shown ? 'Bring back' : 'Open in a window'}
                onClick={floating.toggle}
              />
            )}
            {(watching || filled) && (
              <IconButton
                icon={filled ? 'collapse' : 'expand'}
                label={filled ? 'Leave full screen' : 'Full screen'}
                onClick={() => room.toggleFullscreen(video.current)}
              />
            )}
            <BarButton
              icon="leave"
              label="Leave room"
              variant="danger"
              wordsFrom={watching || filled ? undefined : 0}
              onClick={destination.go}
            />
          </>
        ),
      } : null}
      panel={inside ? {
        chat: (
          <RoomChat log={session.chat} onSend={(text) => session.sendChat(text)} composer={room.composer}>
            <YourName session={session} editor={state.nameEditor} name={state.displayName} suggestion={you.name}>
              {(edit) => state.displayName === null && (
                <p className="room-chat__guest">
                  You write as Guest.
                  <Button {...edit} size="sm" variant="ghost">Add your name</Button>
                </p>
              )}
            </YourName>
          </RoomChat>
        ),
        people: <ViewerPeople session={session} state={state} host={host} suggestion={you.name} />,
        stats: <ViewerStats session={session} state={state} samples={samples} />,
      } : null}
    >
      {view.kind === 'form' ? (
        <JoinForm host={host} suggestion={you.name} onJoin={(name) => onAgain(draftDisplayName(name))} />
      ) : (
        <>
          {inside && (
            <ViewerPicture
              video={video}
              size={size}
              covered={!watching}
              framing={framing}
              onFraming={sendFraming}
              pointer={state.pointer}
              pointing={pointing}
              onPoint={(x, y) => session.point(x, y)}
              onFullscreen={() => room.toggleFullscreen(video.current)}
            />
          )}
          <StageMessage
            message={view.kind === 'message' ? view.message : null}
            actions={view.kind === 'message' && (
              <>
                <MessageAction message={view.message} act={act} friendCode={you.friendCode} />
                {phase.kind === 'ended' && (
                  <Button size="lg" variant={view.message.action ? 'neutral' : 'primary'} onClick={destination.go}>
                    {destination.label}
                  </Button>
                )}
                {phase.kind === 'ended' && isOver(phase.reason) && host && onMessageHost && (
                  <Button size="lg" icon="chat" onClick={onMessageHost}>{`Message ${host}`}</Button>
                )}
              </>
            )}
          />
        </>
      )}
    </RoomFrame>
  );
}

/** Over for everyone, not only for this viewer. */
const isOver = (reason: ViewerEndReason | 'failed') => reason === 'room-ended' || reason === 'room-expired';

function MessageAction({ message: { action }, act, friendCode }: {
  message: Message;
  act: Record<Exclude<StageActionKind, 'copy-friend-code'>, () => void>;
  friendCode: string | null;
}) {
  if (!action) return null;
  if (action.kind === 'copy-friend-code') {
    return friendCode && <CopyButton size="lg" variant="primary" value={friendCode} label={action.label} />;
  }
  return (
    <Button size="lg" variant={action.kind === 'cancel' ? 'neutral' : 'primary'} onClick={act[action.kind]}>
      {action.label}
    </Button>
  );
}

function useSetUp(): () => void {
  const navigate = useNavigate();
  return () => { void navigate('/onboarding'); };
}

/** F shows all of the picture again, also when the stage has no focus. */
function useFitShortcut(watching: boolean, fit: () => void) {
  useEffect(() => {
    if (!watching) return;
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.key.toLowerCase() !== 'f' || isTyping(event.target)) return;
      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
      event.preventDefault();
      fit();
    };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, [fit, watching]);
}
