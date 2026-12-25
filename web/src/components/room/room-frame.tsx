import { useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from 'react';

import { Badge } from '@/components/ui/badge';
import { IconButton } from '@/components/ui/button';
import { countWords } from '@/components/ui/count-words';
import { returnFocus } from '@/components/ui/focus';
import { PaneHeader } from '@/components/ui/pane-header';

import { RoomMark } from './room-mark';
import { RoomPanel, type CardSpot } from './room-panel';
import type { RoomTab } from './room-panel-machine';
import { useKeptFocus } from './use-kept-focus';
import type { RoomView } from './use-room-view';
import { useStageBar } from './use-stage-bar';
import '@/styles/room.css';

interface RoomFrameProps {
  view: RoomView;
  title: string;
  /** A `RoomMeta`: the state, then quiet facts. */
  meta?: ReactNode;
  /** Buttons in the header, before the ones for the chat and theatre. */
  actions?: ReactNode;
  /** The menu at the very end of the header. */
  menu?: ReactNode;
  /** Banners and join requests. They get a row of their own and never cover the picture. */
  notices?: ReactNode;
  /** The size of the picture on the stage, or `null` while there is none. */
  picture: { width: number; height: number } | null;
  /**
   * The controls under the stage. `end` holds what stops or leaves. `note` is a sentence about them
   * until someone dismisses it, and `null` when there is none now. Pin the bar while taps
   * on the picture have another job and can't bring the controls back.
   */
  bar?: { label: string; note?: BarNote | null; start?: ReactNode; end?: ReactNode; pinned?: boolean } | null;
  /** The pages of the side panel. Without them there is no panel. */
  panel?: Record<RoomTab, ReactNode> | null;
  /** The stage: the picture, a `StageMessage`, or one over the other. */
  children: ReactNode;
}

export interface BarNote { text: string; onDismiss: () => void }

/** The room as presenter and viewer both see it: a header, the stage, its controls and a panel. */
export function RoomFrame({
  view, title, meta, actions, menu, notices, picture, bar, panel, children,
}: RoomFrameProps) {
  const { stage, place, tab } = view;
  const paged = stage === 'page';
  const heading = useRef<HTMLHeadingElement>(null);
  const barBox = useRef<HTMLDivElement>(null);
  const finger = useRef(false);
  const [spot, setSpot] = useState<CardSpot | null>(null);
  const stageBar = useStageBar(!paged && picture !== null && !bar?.pinned, barBox);

  useKeptFocus(view.root, () => heading.current ?? view.theatreToggle.current);
  // Coming from another page, focus starts at the top of this one.
  useLayoutEffect(() => {
    if (document.activeElement === document.body) returnFocus(heading.current);
  }, []);

  const tapped = (event: MouseEvent) => {
    if (finger.current && !(event.target as Element).closest('button, a, input')) stageBar.tap();
  };
  const toggles = (
    <>
      {/* A dismissal survives a resize. Always leave a way to bring the panel back. */}
      {panel && <ChatToggle view={view} />}
      {view.canTheatre && (
        <IconButton
          ref={view.theatreToggle}
          icon="theatre"
          label="Theatre"
          shortcut="T"
          pressed={stage === 'theatre'}
          onClick={view.toggleTheatre}
        />
      )}
    </>
  );
  return (
    <div
      ref={view.root}
      className="room"
      data-stage={stage}
      data-panel={panel && tab ? place : undefined}
      data-picture={picture ? '' : undefined}
      data-bar-hidden={stageBar.hidden ? '' : undefined}
      style={picture ? { '--room-picture': `${picture.width} / ${picture.height}` } as CSSProperties : undefined}
    >
      {paged && (
        <PaneHeader
          title={title}
          titleRef={heading}
          avatar={<RoomMark />}
          meta={meta}
        >
          {actions}
          {toggles}
          {menu}
        </PaneHeader>
      )}
      <main className="room-main">
        {/* What the mark on the button shows, for whoever can't see it. */}
        <p role="status" className="sr-only">
          {panel && tab !== 'chat' && view.unread > 0 && `${countWords(view.unread, 'unread')} in the chat`}
        </p>
        <div className="room-notices">{notices}</div>
        <div
          className="room-stage"
          onPointerDown={(event) => { finger.current = event.pointerType === 'touch'; }}
          onClick={tapped}
        >
          {children}
        </div>
        {bar && (
          <div ref={barBox} className="room-bar">
            {bar.note !== undefined && (
              <div className="room-bar__note">
                {/* It stays in the page, so what appears in it is read out. */}
                <p role="status">{bar.note?.text}</p>
                {bar.note && <IconButton icon="close" label="Dismiss" size="sm" onClick={bar.note.onDismiss} />}
              </div>
            )}
            <div role="group" aria-label={bar.label} className="room-bar__controls">
              <div>{bar.start}</div>
              <div>
                {!paged && toggles}
                {bar.end}
              </div>
            </div>
          </div>
        )}
      </main>
      {panel && tab && (
        <RoomPanel view={view} tab={tab} spot={spot} onMove={setSpot}>{panel[tab]}</RoomPanel>
      )}
    </div>
  );
}

/** Shows how much is new while the panel is away. Otherwise its tab does. */
function ChatToggle({ view }: { view: RoomView }) {
  return (
    <IconButton
      ref={view.chatToggle}
      icon="chat"
      label="Chat"
      pressed={view.tab === 'chat'}
      badge={view.tab === null && view.unread > 0 && <Badge count={view.unread} />}
      onClick={view.toggleChat}
    />
  );
}
