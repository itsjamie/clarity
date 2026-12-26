import { borrowFocus } from '@/components/ui/focus';

/** Puts text in the place of what is selected in a field, the way typing does:
 * the browser can undo it, and React hears of it. A value that changed without
 * an event would come back later, or go out although nobody sees it anymore.
 * The cursor is behind the text then, and has the focus. A panel that stays
 * open to pick more keeps the focus itself. */
export function typeText(field: HTMLTextAreaElement, text: string, { stay = false } = {}) {
  if (stay) return borrowFocus(field, () => insert(field, text));
  field.focus();
  insert(field, text);
}

function insert(field: HTMLTextAreaElement, text: string) {
  // Old, but nothing else keeps what someone typed before in the undo history.
  if (document.execCommand?.('insertText', false, text)) return;
  field.setRangeText(text, field.selectionStart, field.selectionEnd, 'end');
  field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text }));
}
