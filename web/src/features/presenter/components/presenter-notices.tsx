import { Banner } from '@/components/ui/banner';
import { IconButton } from '@/components/ui/button';
import type { RoomSnapshot } from '@/generated/protocol';
import type { CaptureProblem } from '@/lib/media/capture-problem';

import type { PresenterNotice, RequestFailureReason, ViewerAction } from '../session/notice-machine';
import { viewerNameIn } from './viewer-name';

/** Something the presenter asked for did not happen. */
export function PresenterNoticeBanner({ notice, snapshot, onDismiss }: {
  notice: PresenterNotice;
  snapshot: RoomSnapshot | null;
  onDismiss: () => void;
}) {
  return (
    <Banner
      tone="error"
      action={<IconButton icon="close" label="Dismiss" size="sm" onClick={onDismiss} />}
    >
      {notice.kind === 'capture-error'
        ? captureText(notice.problem, notice.changing)
        : `${ACTION_FAILED[notice.action.kind](viewerNameIn(snapshot, notice.action.peerId))} ${nextStep(notice.reason)}`}
    </Banner>
  );
}

function captureText(problem: CaptureProblem, changing: boolean): string {
  switch (problem) {
    case 'unsupported':
      return 'This browser can’t share a screen. Use Chrome, Edge or Firefox on a computer.';
    case 'blocked':
      return 'Your computer blocks screen sharing for this browser. Allow it in the system settings, then try again.';
    case 'failed':
      return changing
        ? 'Changing the source didn’t work. What you shared before is still shared.'
        : 'Sharing didn’t start. Try again.';
  }
}

const ACTION_FAILED: Record<ViewerAction['kind'], (name: string) => string> = {
  approve: (name) => `Couldn’t let ${name} in.`,
  reject: (name) => `Couldn’t decline ${name}.`,
  kick: (name) => `Couldn’t remove ${name}.`,
};

function nextStep(reason: RequestFailureReason): string {
  switch (reason) {
    case 'not-connected':
      return 'Try again once you’re connected.';
    case 'room_full':
      return 'The room is full. Raise the viewer limit first.';
    case 'rate_limited':
      return 'Wait a moment, then try again.';
    default:
      return 'Try again.';
  }
}
