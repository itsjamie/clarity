import type { ShareSnapshot, ShareSource } from '@/features/voice/share-publisher';
import { sharedSource } from '@/lib/media/source-name';

export type RunningShare = Extract<ShareSnapshot, { source: ShareSource }>;

/** Your own shared screen, once there is one to show. */
export function runningShare(sharing: ShareSnapshot): RunningShare | undefined {
  return 'source' in sharing ? sharing : undefined;
}

/** "Sharing a window" in the middle of a sentence. */
const what = ({ surface, label }: ShareSource) => sharedSource(surface, label).sharing.slice('Sharing '.length);

/** What your screen does, and what that means for the others. */
export function shareWords(sharing: RunningShare): { title: string; text: string } {
  const { source } = sharing;
  if (sharing.kind === 'starting') return { title: 'Starting to share ' + what(source) + '…', text: 'Nobody sees it yet.' };
  if (sharing.change.kind === 'taking') return { title: 'Switching to ' + what(sharing.change.source) + '…', text: 'Until then nothing changes for the others.' };
  if (sharing.kind === 'paused') return { title: 'Your screen is paused', text: 'Nobody sees it until you resume.' };
  return { title: `You’re sharing ${what(source)}, ${source.sound === 'on' ? 'with its sound' : 'without sound'}.`, text: 'Everyone in this call can see it.' };
}

/** Why there is no preview of your own screen: it would show itself. */
export const mirrorWords = ({ surface }: ShareSource) => surface === 'monitor'
  ? 'Clarity Share is on the screen you share, so there’s no preview.' : 'This is Clarity Share itself, so there’s no preview.';

/** The shape of what a browser captures, before there is a picture. */
export function shapeOf(track: MediaStreamTrack) {
  const { width, height } = track.getSettings();
  return width && height ? width / height : 16 / 9;
}
