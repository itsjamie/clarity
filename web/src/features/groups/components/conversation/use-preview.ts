import { useEffect, useSyncExternalStore, type RefObject } from 'react';
import type { Conversation } from '../../session/channel-machine';
import { useGroupsSession } from '../../session/groups-context';

/** The small picture that the server has for a message. It loads when `place`
 * comes close to the screen. */
export function usePreview(place: RefObject<Element | null>, at: Conversation, messageId: string, exists = true) {
  const { pictures } = useGroupsSession();
  useEffect(() => {
    const node = place.current;
    const root = node?.closest('.history__scroll');
    if (!exists || !node || !root) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.at(-1)!.isIntersecting) pictures.near(at, messageId);
      else pictures.far(messageId);
    }, { root, rootMargin: '400px 0px' });
    observer.observe(node);
    return () => {
      observer.disconnect();
      pictures.far(messageId);
    };
  }, [at, exists, messageId, pictures, place]);
  return useSyncExternalStore(pictures.subscribe, () => pictures.get(messageId));
}
