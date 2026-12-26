/** Whether a key press belongs to an input method, where Enter only accepts a
 * suggestion. Safari ends the composition before that key press and leaves only
 * the old key code 229 on it. Ask this before acting on Enter in any field. */
export function isComposing(event: Pick<KeyboardEvent, 'isComposing' | 'keyCode'>) {
  return event.isComposing || event.keyCode === 229;
}
