import { useState } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { Menu, MenuItem, MenuSeparator } from '@/components/ui/menu';
import { PaneHeader } from '@/components/ui/pane-header';
import type { GroupSnapshot } from '@/generated/protocol';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';
import { sharedGroup } from '../../session/directs';
import { useCommand, useGroups } from '../../session/groups-context';
import { CommandError } from '../command-error';
import { BlockPerson } from './block-person';

/** Someone wants to write to you, or you to them. Nobody can until the other
 * agrees. */
export function DirectRequest({ group, onBack }: { group: GroupSnapshot; onBack?: () => void }) {
  const { roster, nameOf, sharedName } = useGroups();
  const accept = useCommand();
  const dismiss = useCommand();
  const { write } = useInviteCopy();
  const [blocking, block] = useState(false);
  const { peer, state } = group.direct!;
  const incoming = state === 'incoming';
  const name = nameOf(peer);
  const shared = sharedGroup(roster, peer);
  const callsItself = sharedName(peer);
  const heading = usePaneFocus();
  usePageTitle(name, 'Message request');
  const failed = accept.failure ? accept : dismiss;
  return (
    <section className="page" aria-label={'Message request, ' + name}>
      <PaneHeader title={name} titleRef={heading} avatar={<Avatar name={name} size={24} />} meta="Message request" onBack={onBack}>
        <Menu align="end" trigger={props => <IconButton {...props} icon="more" label="More" />}>
          <MenuItem icon="copy" onSelect={() => void write(peer)}>Copy friend code</MenuItem>
          <MenuSeparator />
          <MenuItem danger icon="eye-off" onSelect={() => block(true)}>Block</MenuItem>
        </Menu>
      </PaneHeader>
      <div className="request">
        <div className="card request__card">
          <Avatar name={name} size={72} />
          <div className="request__who">
            <h2>{incoming ? <><bdi>{name}</bdi> wants to message you</> : <>Waiting for <bdi>{name}</bdi> to accept</>}</h2>
            {shared && <p>You’re both in <bdi>{shared.name}</bdi>.</p>}
            {!incoming && <p>You can write as soon as they do.</p>}
            {callsItself && callsItself !== name && <p>They call themselves <bdi>{callsItself}</bdi>.</p>}
            {/* Anybody can choose any name, so the code says who this is. */}
            {name !== peer && <CopyButton look="text" label="Copy friend code" value={peer}><code>{peer}</code></CopyButton>}
          </div>
          <div className="request__actions">
            <Button size="lg" busy={dismiss.busy} disabled={accept.busy} onClick={() => void dismiss.run({ type: 'dismissDirect', id: group.id })}>{incoming ? 'Decline' : 'Cancel request'}</Button>
            {incoming && <Button size="lg" variant="primary" busy={accept.busy} disabled={dismiss.busy} onClick={() => void accept.run({ type: 'acceptDirect', id: group.id })}>Accept</Button>}
          </div>
          <CommandError failure={failed.failure} retry={failed.retry} />
          <p className="quiet">Messages are saved on your server. Whoever runs it can read them.</p>
        </div>
      </div>
      {blocking && <BlockPerson code={peer} onClose={() => block(false)} />}
    </section>
  );
}
