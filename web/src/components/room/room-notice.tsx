import { Button } from '@/components/ui/button';
import type { IconName } from '@/components/ui/icon';
import { PaneHeader } from '@/components/ui/pane-header';
import { usePageTitle } from '@/hooks/use-page-title';

import { RoomMark } from './room-mark';
import { StageMessage } from './stage-message';
import '@/styles/room.css';

interface RoomNoticeProps {
  icon: IconName;
  title: string;
  action: { label: string; go: () => void };
  /** One sentence. */
  children: string;
}

/** A room that cannot open here at all: why, and the way out. */
export function RoomNotice({ icon, title, action, children }: RoomNoticeProps) {
  usePageTitle(title);
  return (
    <div className="room" data-stage="page">
      <PaneHeader title="Clarity Share" avatar={<RoomMark />} />
      <main className="room-main">
        <div className="room-stage">
          <StageMessage
            message={{ icon, title, text: children, busy: false }}
            actions={<Button size="lg" variant="primary" onClick={action.go}>{action.label}</Button>}
          />
        </div>
      </main>
    </div>
  );
}
