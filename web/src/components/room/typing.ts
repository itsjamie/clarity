const FIELD = 'input:not([type="range"], [type="radio"], [type="checkbox"]), textarea, select';

/** Whether letters pressed here are text, so they must not act as shortcuts of the room. */
export function isTyping(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || target.closest(FIELD) !== null);
}
