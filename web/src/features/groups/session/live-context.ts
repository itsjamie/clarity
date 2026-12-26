import { createContext, useContext } from 'react';
import type { FriendPresence, GroupSnapshot, SharedName } from '@/generated/protocol';

/** What is known right now, for whoever tells about people. The last roster
 * stays on screen while the connection is lost, but who is here is old news
 * after a moment. */
interface Live {
  /** Your friends, who wants to be one, and what those call themselves.
   * Undefined while nobody tells. */
  presence?: { friends: readonly FriendPresence[]; requests: readonly string[]; names?: readonly SharedName[] };
  /** Nobody has told about them for so long that it is worth a word. */
  untold: boolean;
  /** The groups. Undefined while nobody tells what goes on in them. */
  roster?: GroupSnapshot[];
  /** The server has not answered for so long that it is worth a word. */
  unreachable: boolean;
}

export const LiveContext = createContext<Live>({ untold: false, unreachable: false });
export const useLive = () => useContext(LiveContext);
