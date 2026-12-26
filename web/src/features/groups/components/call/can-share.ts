/** Phones have no way to capture the screen in a browser. */
export function canShare() {
  return typeof navigator.mediaDevices?.getDisplayMedia === 'function';
}
