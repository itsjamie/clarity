import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, type RefObject } from 'react';
import { flushSync } from 'react-dom';

import { returnFocus } from '@/components/ui/focus';
import { touchFirst } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { THEATRE_TOGGLE_EVENT } from '@/hooks/use-theatre-mode';
import type { ChatLog } from '@/lib/chat/chat-log';
import { isComposing } from '@/utils/composition';

import {
  RESTING_PANEL, roomPanelTransition, shownTab, unreadMessages, type PanelPlace, type RoomTab,
} from './room-panel-machine';
import { STAGE_PAGE, stageViewTransition, type StageView, type StageViewEvent } from './stage-view-machine';
import { isTyping } from './typing';
import { usePagePlace } from './use-room-layout';

interface RoomViewOptions {
  chat: ChatLog;
  /** In the room, so there is a panel. Outside there is only the page with its message. */
  inside: boolean;
  /** Something is on the stage, so there is a point in giving it more space. */
  picture: boolean;
}

/** How the room is laid out, and what changes that. The frame, the bar and the chat share one. */
export interface RoomView {
  stage: StageView['kind'];
  place: PanelPlace;
  /** The tab on screen, or `null` while the panel is out of the way. */
  tab: RoomTab | null;
  /** Messages from others that have not been on screen. */
  unread: number;
  /** Theatre can be turned on, or off again. */
  canTheatre: boolean;
  /** Also what full screen shows. */
  root: RefObject<HTMLDivElement | null>;
  panel: RefObject<HTMLElement | null>;
  composer: RefObject<HTMLTextAreaElement | null>;
  chatToggle: RefObject<HTMLButtonElement | null>;
  theatreToggle: RefObject<HTMLButtonElement | null>;
  toggleChat: () => void;
  selectTab: (tab: RoomTab) => void;
  closePanel: () => void;
  toggleTheatre: () => void;
  /** `video` is what an iPhone can show full screen, where it takes nothing else. */
  toggleFullscreen: (video?: HTMLVideoElement | null) => void;
}

/**
 * Runs the stage and panel machines for one room: T and the palette toggle theatre, and one Escape
 * closes one layer, the panel over the picture before theatre. Menus and dialogs keep their Escape.
 */
export function useRoomView({ chat, inside, picture }: RoomViewOptions): RoomView {
  const [stage, sendStage] = useReducer(stageViewTransition, STAGE_PAGE);
  const [panelState, sendPanel] = useReducer(roomPanelTransition, RESTING_PANEL);
  const { entries } = useSessionState(chat);
  const pagePlace = usePagePlace();
  const place = stage.kind === 'page' ? pagePlace : 'card';
  const tab = inside ? shownTab(panelState, place) : null;
  const latest = entries.at(-1)?.id ?? 0;
  const canTheatre = inside && (picture || stage.kind === 'theatre') && stage.kind !== 'fullscreen';

  const root = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const composer = useRef<HTMLTextAreaElement>(null);
  const chatToggle = useRef<HTMLButtonElement>(null);
  const theatreToggle = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => sendPanel({ kind: 'moved' }), [place]);
  useLayoutEffect(() => {
    if (tab === 'chat') sendPanel({ kind: 'displayed', through: latest, place });
  }, [latest, place, tab]);

  // The buttons that switch views move from the header into the bar and back. Focus goes along.
  const changeStage = useCallback((event: StageViewEvent) => {
    const from = document.activeElement;
    flushSync(() => sendStage(event));
    if (from && !from.isConnected) returnFocus(theatreToggle.current);
  }, []);
  const toggleTheatre = useCallback(() => {
    if (canTheatre) changeStage({ kind: 'toggle' });
  }, [canTheatre, changeStage]);

  const closePanel = useCallback(() => {
    const held = panel.current?.contains(document.activeElement);
    flushSync(() => sendPanel({ kind: 'close', place }));
    if (held) returnFocus(chatToggle.current);
  }, [place]);
  const toggleChat = useCallback(() => {
    flushSync(() => sendPanel({ kind: 'toggle', tab: 'chat', place }));
    // Gone when that closed it. On a touch screen focus would open the keyboard.
    if (!touchFirst()) composer.current?.focus({ preventScroll: true });
  }, [place]);
  const selectTab = useCallback((to: RoomTab) => sendPanel({ kind: 'select', tab: to }), []);

  useEffect(() => {
    if (!inside) return;
    const press = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key === 'Escape') {
        if (isComposing(event)) return;
        if (tab !== null && (place === 'drawer' || place === 'card')) closePanel();
        else changeStage({ kind: 'escape' });
      } else if (event.key.toLowerCase() === 't' && !isTyping(event.target)) {
        event.preventDefault();
        toggleTheatre();
      }
    };
    window.addEventListener('keydown', press);
    window.addEventListener(THEATRE_TOGGLE_EVENT, toggleTheatre);
    return () => {
      window.removeEventListener('keydown', press);
      window.removeEventListener(THEATRE_TOGGLE_EVENT, toggleTheatre);
    };
  }, [changeStage, closePanel, inside, place, tab, toggleTheatre]);

  useEffect(() => {
    const report = () => changeStage({ kind: document.fullscreenElement === root.current ? 'entered' : 'left' });
    document.addEventListener('fullscreenchange', report);
    return () => document.removeEventListener('fullscreenchange', report);
  }, [changeStage]);

  // A room that is over says so on the page.
  useEffect(() => {
    if (inside) return;
    if (stage.kind === 'fullscreen') void document.exitFullscreen().catch(ignore);
    else sendStage({ kind: 'escape' });
  }, [inside, stage.kind]);

  const toggleFullscreen = useCallback((video?: IPhoneVideo | null) => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(ignore);
    else if (root.current?.requestFullscreen) void root.current.requestFullscreen().catch(ignore);
    else video?.webkitEnterFullscreen?.();
  }, []);

  return {
    stage: stage.kind, place, tab, canTheatre,
    unread: unreadMessages(entries, panelState.read),
    root, panel, composer, chatToggle, theatreToggle,
    toggleChat, selectTab, closePanel, toggleTheatre, toggleFullscreen,
  };
}

type IPhoneVideo = HTMLVideoElement & { webkitEnterFullscreen?: () => void };

/** The browser says no when it wants a press first. The view then stays as it is. */
function ignore() {}
