import { act, screen, within } from '@testing-library/react';
import type { ShareSource } from '@/features/voice/share-publisher';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import { openGroups } from './app';
import { group, mara, member, text, voice, you } from './groups-server';
import { press } from './press';
import { audio } from './voice';

// A call in the channel Lounge, for a test that mocks the voice engine with `testing/voice`.

type Person = VoiceSnapshot['participants'][number];
type Watched = VoiceSnapshot['screens'][number];

export const lounge = { groupId: 'g', channelId: 'c' };
export const crewMembers = [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })];
export const crew = group({ voiceEnabled: true, members: crewMembers, channels: [text('t', 'general'), voice('c', 'Lounge'), voice('d', 'Games')] });
export const grant = (channelId = 'c') => ({ type: 'voiceJoined', token: 'secret-token', peerTicket: 'peer-ticket', groupId: 'g', channelId }) as const;

export const person = (name: string, more: Partial<Person> = {}): Person =>
  ({ identity: 'id-' + name, name, local: name === you, muted: true, speaking: false, volume: 100, locallyMuted: false, ...more });

/** What someone else shares. */
export const screenOf = (name: string, more: Partial<Watched> = {}): Watched => ({
  id: 'screen-' + name, identity: 'id-' + name, watching: false, paused: false, hasAudio: false, volume: 100, quality: { kind: 'auto' }, ...more,
} as Watched);

/** A picture that never arrives, because jsdom plays none. */
export const pictureTrack = (id = 'picture') => ({ id, getSettings: () => ({ width: 1920, height: 1080 }) }) as unknown as MediaStreamTrack;

export const sourceOf = (more: Partial<ShareSource> = {}): ShareSource => ({ track: pictureTrack(), surface: 'window', label: '', sound: 'off', ...more });

/** What you share yourself. */
export const shared = (kind: 'live' | 'paused' = 'live', source = sourceOf()) => ({ kind, source, change: { kind: 'none' } }) as const;

export const sidebar = () => within(screen.getByRole('navigation', { name: 'Weekend crew' }));
export const call = () => within(screen.getByRole('region', { name: 'Call' }));
export const panel = () => within(screen.getByRole('region', { name: 'Current call' }));
export const tell = (change: Partial<VoiceSnapshot>) => act(() => audio.change(change));

/** What this browser can capture. jsdom has nothing of its own. */
export function devices(mediaDevices: object) {
  Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: mediaDevices });
}

/** Lets a video take a stream. jsdom has neither. */
export function stubPlayback() {
  vi.stubGlobal('MediaStream', class { constructor(readonly tracks: MediaStreamTrack[]) {} });
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
}

/** Asks for the call. The server has not answered yet. */
export async function join() {
  const app = await openGroups(crew);
  app.socket.page([]);
  press(sidebar().getByRole('button', { name: 'Lounge' }));
  expect(app.socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
  return app;
}

export async function inCall() {
  const app = await join();
  app.socket.ok(grant());
  await panel().findByText('Connected');
  return app;
}
