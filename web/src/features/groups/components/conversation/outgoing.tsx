import { memo } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import type { ReplyPreview } from '@/generated/protocol';
import type { Conversation } from '../../session/channel-machine';
import { canRetry } from '../../session/command-outcome';
import type { Outgoing } from '../../session/drafts-machine';
import { explain } from '../../session/errors';
import { useGroupsSession } from '../../session/groups-context';
import { Quote } from './message';
import { MessageText } from './message-text-view';
import { Trouble } from './trouble';
import type { People } from './use-people';

interface OutgoingMessageProps {
  at: Conversation;
  item: Outgoing;
  reply?: ReplyPreview;
  grouped: boolean;
  people: People;
  /** Goes on to the message box, because the pressed button is gone. */
  onDecided: () => void;
}

/** In short, because the button beside it says what to do. */
function reason(failure: Extract<Outgoing, { kind: 'unsent' }>['failure']) {
  if (failure.kind === 'unconfirmed') return 'The connection was lost. Trying again soon won’t post it twice.';
  if (failure.kind === 'unsent' && failure.reason === 'offline') return 'You were offline.';
  return explain({ type: 'postMessage' }, failure);
}

/** A message on its way. It stands exactly where the message will be, so
 * nothing moves when the server has it. One that could not be sent waits here
 * with its text until the user decides. */
export const OutgoingMessage = memo(function OutgoingMessage({ at, item, reply, grouped, people, onDecided }: OutgoingMessageProps) {
  const session = useGroupsSession();
  const { post } = item;
  const { name } = people.find(people.you);
  const state = item.kind === 'sending' && <span className="message__sending" role="status">Sending…</span>;
  return (
    <div className="message message--outgoing" data-state={item.kind} data-grouped={grouped || undefined}>
      {reply && <Quote reply={reply} people={people} />}
      {grouped ? <span /> : <Avatar name={name} size={36} />}
      <div className="message__content">
        {!grouped && <p className="message__head"><bdi className="message__name">{name}</bdi></p>}
        <MessageText body={post.body} people={people} />
        {item.kind === 'unsent' && <Trouble text={'Not sent. ' + reason(item.failure)}>
          {canRetry(item.failure) && <Button size="sm" onClick={() => {
            session.postAgain(at, post.nonce);
            onDecided();
          }}>Try again</Button>}
          <Button size="sm" variant="ghost" onClick={() => {
            session.draft(at, { kind: 'discard', nonce: post.nonce });
            onDecided();
          }}>Discard</Button>
        </Trouble>}
      </div>
      {state}
    </div>
  );
});
