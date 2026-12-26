import { useEffect, useRef } from 'react';

export interface GlobalHotkeyHandlers {
  /** Ctrl/Cmd+K */
  onTogglePalette: () => void;
  /** Ctrl/Cmd+N */
  onCreateRoom: () => void;
  /** Ctrl/Cmd+Shift+A */
  onAddFriend: () => void;
  /** Ctrl/Cmd+Comma */
  onOpenSettings: () => void;
}

/**
 * App-wide keyboard shortcuts. Every binding needs Ctrl or Cmd and none is used
 * for editing text, so they also work from a field: the message box has focus
 * most of the time. Alt is left out, because AltGr reports as Ctrl+Alt while
 * someone types. A dialog keeps its key presses, so nothing opens on top of it.
 */
export function useGlobalHotkeys(handlers: GlobalHotkeyHandlers): void {
  const handlersRef = useRef(handlers);
  handlersRef.current = handlers;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.metaKey && !event.ctrlKey) return;
      if (event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === 'k' && !event.shiftKey) {
        event.preventDefault();
        handlersRef.current.onTogglePalette();
      } else if (key === 'n' && !event.shiftKey) {
        event.preventDefault();
        handlersRef.current.onCreateRoom();
      } else if (key === 'a' && event.shiftKey) {
        event.preventDefault();
        handlersRef.current.onAddFriend();
      } else if (key === ',' && !event.shiftKey) {
        event.preventDefault();
        handlersRef.current.onOpenSettings();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);
}
