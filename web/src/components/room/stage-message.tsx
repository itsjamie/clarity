import type { ReactNode } from 'react';

import { EmptyState } from '@/components/ui/empty-state';
import type { IconName } from '@/components/ui/icon';

export interface StageMessageText {
  icon: IconName;
  title: string;
  /** One sentence. */
  text: string | null;
  /** Something is under way and ends by itself. */
  busy: boolean;
}

interface StageMessageProps {
  /** `null` while there is a picture. */
  message: StageMessageText | null;
  /** The one thing to do about it. */
  actions?: ReactNode;
}

/** Fills the stage while there is no picture. It stays in the page, so every change is read out. */
export function StageMessage({ message, actions }: StageMessageProps) {
  return (
    <div className="room-message" role="status">
      {message && (
        <EmptyState icon={message.icon} busy={message.busy} title={message.title} actions={actions}>
          {message.text}
        </EmptyState>
      )}
    </div>
  );
}
