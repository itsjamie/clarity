import { savesData } from '@/hooks/use-media';
import type { Conversation } from './channel-machine';
import { TransferError } from './file-transfer';
import { galleryTransition, nextPicture, noPictures, type GalleryEvent } from './pictures-machine';

interface Options {
  fetch: (at: Conversation, messageId: string, signal: AbortSignal) => Promise<Blob>;
  /** Whether one can load right now, next to the files that people move. */
  free: () => boolean;
}

/** Loads the small pictures of messages near the screen, and keeps them while
 * their messages are in memory. */
export class Pictures {
  constructor(private readonly options: Options) {}

  #gallery = noPictures;
  #transfer?: { id: string; cancel: AbortController };
  #timer?: number;
  /** How large a picture was. The next time its place has the right size. */
  readonly #sizes = new Map<string, { width: number; height: number }>();
  readonly #listeners = new Set<() => void>();

  /** False for someone who asked the browser to save data. Then each one waits
   * for a press. */
  readonly automatic = !savesData();

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };
  get = (id: string) => this.#gallery.pictures.get(id);
  sizeOf = (id: string) => this.#sizes.get(id);

  /** It is on screen, or will be soon. */
  near = (at: Conversation, id: string) => { if (this.automatic) this.#step({ kind: 'near', at, id }); };
  far = (id: string) => this.#step({ kind: 'far', id });
  /** Someone wants to see it. */
  ask = (at: Conversation, id: string) => this.#step({ kind: 'ask', at, id });

  /** Forgets the pictures of all other messages. */
  keep(ids: ReadonlySet<string>) {
    for (const id of this.#sizes.keys()) if (!ids.has(id)) this.#sizes.delete(id);
    this.#step({ kind: 'keep', ids });
  }

  /** Goes on once there may be room. */
  resume() {
    window.clearTimeout(this.#timer);
    const next = nextPicture(this.#gallery, performance.now());
    if (!next) return;
    if (next.kind === 'wait') this.#timer = window.setTimeout(() => this.resume(), next.wait);
    else if (next.asked || this.options.free()) void this.#load(next.at, next.id);
  }

  async #load(at: Conversation, id: string) {
    const transfer = this.#transfer = { id, cancel: new AbortController() };
    const { signal } = transfer.cancel;
    this.#step({ kind: 'start', id, now: performance.now() });
    let event: GalleryEvent;
    try {
      const image = await createImageBitmap(await this.options.fetch(at, id, signal));
      if (signal.aborted) return image.close();
      this.#sizes.set(id, { width: image.width, height: image.height });
      event = { kind: 'loaded', id, image };
    } catch (error) {
      if (signal.aborted) return;
      // A picture that cannot be drawn stays that way.
      event = { kind: 'failed', id, now: performance.now(), error: error instanceof TransferError ? error.code : 'invalid' };
    }
    this.#transfer = undefined;
    this.#step(event);
  }

  #step(event: GalleryEvent) {
    const before = this.#gallery;
    const next = this.#gallery = galleryTransition(before, event);
    if (next === before) return;
    if (this.#transfer && !next.pictures.has(this.#transfer.id)) {
      this.#transfer.cancel.abort();
      this.#transfer = undefined;
    }
    this.resume();
    if (next.pictures === before.pictures) return;
    this.#listeners.forEach(listener => listener());
    // Nothing draws them anymore.
    for (const [id, picture] of before.pictures) if (picture.kind === 'shown' && this.get(id) !== picture) picture.image.close();
  }
}
