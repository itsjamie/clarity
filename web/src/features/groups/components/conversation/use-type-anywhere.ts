import { useEffect, type RefObject } from 'react';
import { isTyping } from '@/components/room/typing';
import { useGroupsSession } from '../../session/groups-context';

/** Whoever goes on after a shorter pause is in the middle of a word. */
const PAUSE_MS = 1_000;

/** Whoever types means the message box, wherever the last press left the focus.
 * Letters keep their meaning in another field, in a menu, and for push to talk.
 * When a field goes away while someone types in it, such as the search of a panel
 * whose message was deleted, the rest of the word is not a message. */
export function useTypeAnywhere(box: RefObject<HTMLElement | null>) {
  const { media } = useGroupsSession();
  useEffect(() => {
    /** Where the word that someone types belongs: to a field, or to nothing once that is gone. */
    let word: { field: Element } | { until: number } | undefined;
    const note = ({ target, key }: KeyboardEvent) => {
      if (isTyping(target)) word = key.length === 1 || key === 'Backspace' ? { field: target as Element } : undefined;
    };
    const removed = new MutationObserver(() => {
      if (word && 'field' in word && !word.field.isConnected) word = { until: performance.now() + PAUSE_MS };
    });
    removed.observe(document.body, { childList: true, subtree: true });
    // After a press someone means what they type.
    const forget = () => { word = undefined; };
    const press = (event: KeyboardEvent) => {
      const { target } = event;
      // AltGr writes characters, and reports as Ctrl and Alt.
      const shortcut = (event.ctrlKey || event.altKey || event.metaKey) && !event.getModifierState('AltGraph');
      if (shortcut || event.defaultPrevented || event.key.length !== 1 || event.key === ' ' || isTyping(target)) return;
      if (target instanceof Element && target.closest('[popover], dialog')) return;
      const call = media.getSnapshot()?.snapshot;
      if (event.code === 'KeyV' && call?.kind === 'connected' && call.pushToTalk) return;
      const now = performance.now();
      if (word && 'until' in word && now < word.until) {
        word.until = now + PAUSE_MS;
        return;
      }
      // The character lands where the focus is once this is over.
      box.current?.focus();
    };
    window.addEventListener('keydown', note, true);
    window.addEventListener('pointerdown', forget, true);
    window.addEventListener('keydown', press);
    return () => {
      removed.disconnect();
      window.removeEventListener('keydown', note, true);
      window.removeEventListener('pointerdown', forget, true);
      window.removeEventListener('keydown', press);
    };
  }, [box, media]);
}
