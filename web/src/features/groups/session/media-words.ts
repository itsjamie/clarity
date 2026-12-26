import type { MediaKind } from '@/generated/protocol';

/** A time as players show it: 0:12, 1:05 or 1:02:05. */
export function playTime(seconds: number) {
  const whole = Math.floor(seconds);
  const two = (number: number) => String(number % 60).padStart(2, '0');
  const minutes = Math.floor(whole / 60);
  const hours = Math.floor(minutes / 60);
  return (hours ? hours + ':' + two(minutes) : minutes) + ':' + two(whole);
}

/** How long something plays, to the nearest second. Even the shortest has one. */
export const lengthOf = (milliseconds: number) => playTime(Math.max(1, Math.round(milliseconds / 1000)));

/** The text of a message that is only a voice message or a video. Lists, alerts
 * and apps that do not know them show it. The server and the desktop have the
 * same rule, and `generated/media-words.json` has examples from it. */
export function mediaWords(kind: MediaKind, milliseconds: number) {
  return (kind === 'voice' ? 'Voice message' : 'Video') + ' (' + lengthOf(milliseconds) + ')';
}
