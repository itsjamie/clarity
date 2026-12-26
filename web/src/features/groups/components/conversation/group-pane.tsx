import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { PaneHeader } from '@/components/ui/pane-header';
import type { GroupSnapshot } from '@/generated/protocol';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import { useGroups } from '../../session/groups-context';
import { canManage } from '../../session/permissions';
import { ChannelDialog } from '../settings/channel-dialog';

/** A group that has no text channel to open. */
export function GroupPane({ group, onBack }: { group: GroupSnapshot; onBack?: () => void }) {
  const { code } = useGroups();
  const heading = usePaneFocus();
  const [adding, add] = useState(false);
  usePageTitle(group.name);
  const manager = canManage(group, code);
  return (
    <section className="page" aria-label={group.name}>
      <PaneHeader title={group.name} titleRef={heading} onBack={onBack} />
      <div className="request">
        <EmptyState icon="hash" title="No text channels yet" actions={manager &&
          <Button size="lg" variant="primary" icon="plus" onClick={() => add(true)}>Add a channel</Button>}>
          {manager ? 'Messages go in channels. Add the first one.' : 'The owner or a moderator can add one.'}
        </EmptyState>
      </div>
      {adding && <ChannelDialog group={group} kind="text" onClose={() => add(false)} />}
    </section>
  );
}
