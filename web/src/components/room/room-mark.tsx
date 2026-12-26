import clarityLogoUrl from '@/assets/clarity-logo.svg';

/** The app's logo in the header of a room. The title next to it says the rest. */
export function RoomMark() {
  return <img className="room-mark" src={clarityLogoUrl} alt="" />;
}
