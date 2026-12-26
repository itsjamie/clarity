/** No browser on a phone or a tablet can share its screen. */
export const onPhoneOrTablet = () => /Android|iPhone|iPad|iPod/iu.test(navigator.userAgent);

/** Why nobody can present a room from here and what to do about it, or nothing. */
export function sharingProblem(): string | undefined {
  if (!window.isSecureContext) return 'Sharing a screen needs a secure address. Open this server with https.';
  if (onPhoneOrTablet()) return 'Phones and tablets can watch a room, but can’t share their screen. Create the room on a computer.';
  if (!navigator.mediaDevices?.getDisplayMedia || typeof RTCPeerConnection === 'undefined') {
    return 'This browser can’t share a screen. Try Chrome, Edge or Firefox.';
  }
  return undefined;
}
