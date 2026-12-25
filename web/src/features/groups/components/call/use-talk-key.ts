import { useEffect } from 'react';
import type { VoiceEngine } from '@/features/voice/voice-engine';
import { isComposing } from '@/utils/composition';

/** Where a letter already means something: text, or the menu row it starts. */
function takesLetters(target: EventTarget | null) {
  return target instanceof Element &&
    target.closest('input:not([type="checkbox"], [type="range"], [type="radio"]), select, textarea, [contenteditable], [role="textbox"], [role="menu"]');
}

function talkPress(event: KeyboardEvent) {
  return !event.repeat && !isComposing(event) &&
    !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && !document.hidden;
}

/** Space or Enter on a button that is held to talk. */
function buttonKey(event: KeyboardEvent) {
  return (event.key === ' ' || event.key === 'Enter') &&
    event.target instanceof Element && !!event.target.closest('[data-hold-to-talk]');
}

/** A voice message in the making is for nobody in the call. */
const recording = () => !!document.querySelector('[data-recording]');

/** Holding V opens the microphone, on every page and under every dialog. Letting
 * go, moving into a text field or turning push to talk off closes it. Dialogs
 * and controls may keep key events to themselves, so this hears them first. */
export function useTalkKey(engine: Pick<VoiceEngine, 'keyDown' | 'keyUp'> | undefined, enabled: boolean) {
  useEffect(() => {
    if (!engine || !enabled) return;
    const down = (event: KeyboardEvent) => {
      if (!talkPress(event) || takesLetters(event.target)) return;
      if ((event.code === 'KeyV' && !recording()) || buttonKey(event)) engine.keyDown();
    };
    const up = (event: KeyboardEvent) => {
      if (event.code === 'KeyV' || buttonKey(event)) engine.keyUp();
    };
    const focus = (event: FocusEvent) => { if (takesLetters(event.target)) engine.keyUp(); };
    window.addEventListener('keydown', down, true);
    window.addEventListener('keyup', up, true);
    window.addEventListener('focusin', focus, true);
    return () => {
      window.removeEventListener('keydown', down, true);
      window.removeEventListener('keyup', up, true);
      window.removeEventListener('focusin', focus, true);
      engine.keyUp();
    };
  }, [engine, enabled]);
}
