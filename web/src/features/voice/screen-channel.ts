import { Track, type Room, type TrackPublishOptions } from 'livekit-client';
import type { ScreenEvent, ScreenRequest } from '@/generated/protocol';
import validate from '@/generated/screen-event-validator';
import { permission, receive, type Channel } from './screen-channel-machine';
import { ServerFeed } from './server-feed';

type LocalScreen = {
  id: string;
  video: MediaStreamTrack;
  settings: TrackPublishOptions;
  paused: boolean;
  audio?: MediaStreamTrack;
};

/** A Watch can be sent before there is a LiveKit publication. Only the
 * admitted seat can announce a screen or request an upload. */
export class ScreenChannel {
  readonly kind = 'screens' as const;
  readonly ready: Promise<void>;
  readonly #socket: WebSocket;
  readonly #video: ServerFeed;
  readonly #audio: ServerFeed;
  #state: Channel = { kind: 'opening' };
  #screen?: LocalScreen;

  constructor(url: string, ticket: string, room: Room, changed: () => void, fail: () => void) {
    this.#video = new ServerFeed(room, fail);
    this.#audio = new ServerFeed(room, fail);
    const socket = this.#socket = new WebSocket(new URL('/api/v1/voice/screens', url));
    this.ready = new Promise<void>((resolve, reject) => {
      socket.onopen = () => this.#send({ kind: 'hello', ticket });
      socket.onclose = () => {
        reject(new Error('Screen control closed'));
        if (this.#state.kind !== 'closed') fail();
      };
      socket.onmessage = message => {
        if (this.#state.kind === 'closed') return;
        try {
          if (typeof message.data !== 'string') return fail();
          const event: unknown = JSON.parse(message.data);
          if (!validate(event)) return fail();
          this.#state = receive(this.#state, event as ScreenEvent);
          if (this.#state.kind !== 'ready') return fail();
          resolve();
          this.#sync();
          changed();
        } catch { fail(); }
      };
    });
  }

  get identity() { return this.#state.kind === 'ready' ? this.#state.identity : undefined; }

  offer(publisher: string) {
    if (this.#state.kind !== 'ready') return;
    const screen = this.#state.update.screens.find(s => s.publisher === publisher)?.screen;
    if (screen && screen.kind !== 'off') return screen;
  }

  select(ids: readonly string[]) {
    this.#send({ kind: 'select', ids: ids.filter(id => id.includes('/')) });
  }

  share(screen?: LocalScreen) {
    this.#screen = screen;
    this.#sync();
    this.#send({ kind: 'publish', screen: screen
      ? { kind: screen.paused ? 'paused' : 'live', id: screen.id, sound: !!screen.audio }
      : { kind: 'off' } });
  }

  #send(message: ScreenRequest) {
    if (this.#state.kind !== 'closed' && this.#socket.readyState === WebSocket.OPEN) {
      this.#socket.send(JSON.stringify(message));
    }
  }

  #sync() {
    const screen = this.#screen;
    const upload = permission(this.#state, screen);
    this.#video.set(screen?.video, screen?.settings, upload);
    this.#audio.set(upload.kind === 'sending' ? screen?.audio : undefined, { source: Track.Source.ScreenShareAudio });
  }

  close() {
    this.#state = receive(this.#state, { kind: 'close' });
    this.#screen = undefined;
    this.#sync();
    this.#socket.close();
  }
}
