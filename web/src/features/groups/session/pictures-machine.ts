import type { GroupError } from '@/generated/protocol';
import type { Conversation } from './channel-machine';

/**
 * The small picture of a file that came with a message. The server makes it, so
 * it stays small whatever the file holds, and only this one loads by itself.
 * Waiting is in line, and loading has the only transfer. Shown is decoded.
 * Failed says why. Someone can ask for that one again, and one that nobody asked
 * for gets another chance when it comes back on screen.
 */
export type Picture =
  | { kind: 'waiting' | 'loading'; at: Conversation; asked: boolean; tries: number }
  | { kind: 'shown'; image: ImageBitmap }
  | { kind: 'failed'; asked: boolean; error: GroupError };

/**
 * The pictures of all messages in memory.
 * One that comes near the screen gets in line. If it leaves before its turn, it
 * gives the place up, unless someone asked for it. The server counts the
 * transfers of everyone behind one address, and people need some for files of
 * their own. So these go one at a time and only a few in a minute, and they
 * rest when the server is busy. What someone asks for goes first, waits for
 * nothing, and fails at once with its reason.
 * Every event names its message, and only one that still waits or loads can
 * start or end. Keep drops everything about messages that are gone. No terminal
 * state.
 */
export interface Gallery {
  /** By message. The one that came on screen last is at the end. */
  readonly pictures: ReadonlyMap<string, Picture>;
  /** What is on screen, or close to it. */
  readonly near: ReadonlySet<string>;
  /** When transfers started that nobody asked for, in milliseconds. */
  readonly starts: readonly number[];
  /** Until then no other one starts by itself. */
  readonly rest: number;
}

export type GalleryEvent =
  | { kind: 'near' | 'ask'; id: string; at: Conversation }
  | { kind: 'far'; id: string }
  | { kind: 'start'; id: string; now: number }
  | { kind: 'loaded'; id: string; image: ImageBitmap }
  | { kind: 'failed'; id: string; error: GroupError; now: number }
  | { kind: 'keep'; ids: ReadonlySet<string> };

export const noPictures: Gallery = { pictures: new Map(), near: new Set(), starts: [], rest: 0 };

/** The server allows 24 transfers a minute. Half of them stay for people. */
const PER_MINUTE = 12;
const MINUTE = 60_000;
/** Decoded pictures take memory. This many cover a few screens. */
const SHOWN = 40;
const TRIES = 3;
/** How long to rest after an error that passes. */
const rests: Partial<Record<GroupError, number>> = { limitReached: 5_000, unavailable: 15_000, rateLimited: 30_000 };

export function galleryTransition(gallery: Gallery, event: GalleryEvent): Gallery {
  const { pictures, near } = gallery;
  const put = (id: string, picture: Picture, last = false) => {
    const next = new Map(pictures);
    if (last) next.delete(id);
    return next.set(id, picture);
  };
  switch (event.kind) {
    case 'near': {
      const { id, at } = event;
      const picture = pictures.get(id);
      const passed = picture?.kind === 'failed' && !picture.asked && picture.error in rests;
      return {
        ...gallery, near: new Set([...near, id]),
        pictures: !picture || passed ? put(id, { kind: 'waiting', at, asked: false, tries: 0 }, true)
          : picture.kind === 'shown' ? put(id, picture, true) : pictures,
      };
    }
    case 'far': {
      const picture = pictures.get(event.id);
      const leaves = picture?.kind === 'waiting' && !picture.asked;
      return {
        ...gallery, near: new Set([...near].filter(id => id !== event.id)),
        pictures: leaves ? new Map([...pictures].filter(([id]) => id !== event.id)) : pictures,
      };
    }
    case 'ask': {
      const picture = pictures.get(event.id);
      if (picture?.kind === 'shown' || picture?.kind === 'loading') return gallery;
      return { ...gallery, pictures: put(event.id, { kind: 'waiting', at: event.at, asked: true, tries: 0 }) };
    }
    case 'start': {
      const picture = pictures.get(event.id);
      if (picture?.kind !== 'waiting') return gallery;
      return {
        ...gallery, pictures: put(event.id, { ...picture, kind: 'loading' }),
        starts: picture.asked ? gallery.starts : [...gallery.starts.filter(start => start > event.now - MINUTE), event.now],
      };
    }
    case 'loaded': {
      if (pictures.get(event.id)?.kind !== 'loading') return gallery;
      const next = put(event.id, { kind: 'shown', image: event.image });
      const away = [...next].filter(([id, picture]) => picture.kind === 'shown' && id !== event.id && !near.has(id));
      const many = [...next.values()].filter(picture => picture.kind === 'shown').length - SHOWN;
      for (const [id] of away.slice(0, Math.max(0, many))) next.delete(id);
      return { ...gallery, pictures: next };
    }
    case 'failed': {
      const picture = pictures.get(event.id);
      if (picture?.kind !== 'loading') return gallery;
      const { asked, tries } = picture;
      const pause = asked ? undefined : rests[event.error];
      const again = pause !== undefined && tries + 1 < TRIES;
      return {
        ...gallery, rest: pause === undefined ? gallery.rest : event.now + pause,
        pictures: put(event.id, again ? { ...picture, kind: 'waiting', tries: tries + 1 } : { kind: 'failed', asked, error: event.error }),
      };
    }
    case 'keep': {
      if ([...pictures.keys(), ...near].every(id => event.ids.has(id))) return gallery;
      return {
        ...gallery, near: new Set([...near].filter(id => event.ids.has(id))),
        pictures: new Map([...pictures].filter(([id]) => event.ids.has(id))),
      };
    }
  }
}

/** The picture whose turn it is, or how long nothing may start. */
export function nextPicture({ pictures, starts, rest }: Gallery, now: number) {
  const line = [...pictures].flatMap(([id, picture]) => picture.kind === 'waiting' ? [{ id, at: picture.at, asked: picture.asked }] : []);
  const first = line.find(({ asked }) => asked) ?? line[0];
  if (!first || [...pictures.values()].some(({ kind }) => kind === 'loading')) return;
  const oldest = starts.filter(start => start > now - MINUTE).at(-PER_MINUTE);
  const wait = first.asked ? 0 : Math.max(rest - now, oldest === undefined ? 0 : oldest + MINUTE - now);
  return wait > 0 ? { kind: 'wait' as const, wait } : { kind: 'start' as const, ...first };
}
