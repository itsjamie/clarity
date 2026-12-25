import { messageRoom } from '../../session/channel-machine';

/** By how much a text is too long for a message, or 0. The limit itself is far
 * away, and nobody needs to know it before. */
export const excess = (body: string) => Math.max(0, -messageRoom(body));
