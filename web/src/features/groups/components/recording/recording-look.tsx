import type { CSSProperties } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { replyTarget, resolveReply, sameConversation, type Conversation } from '../../session/channel-machine';
import { useDraft, useGroups, useGroupsSession } from '../../session/groups-context';
import type { Film } from '../../session/screen-recording-machine';
import { Audience } from '../conversation/composer-parts';
import { save } from '../conversation/use-file';
import { VideoPlayer } from '../conversation/video-player';

/** Shows a recording to the one who made it, before anyone else can see it.
 * Closing the look keeps it in the message box of its conversation. */
export function RecordingLook({ at, film: { file, media } }: { at: Conversation; film: Film }) {
  const session = useGroupsSession();
  const { roster, nameOf, chat } = useGroups();
  const { reply } = useDraft(at);
  const { recorder } = session;
  const group = roster.find(({ id }) => id === at.groupId);
  const channel = group?.channels.find(({ id }) => id === at.channelId);
  const open = group && channel && group.direct?.state !== 'archived' && file.size <= (group.media?.size ?? 0);
  const answer = chat.kind === 'page' && sameConversation(chat.query, at) ? resolveReply(reply, chat) : reply;
  const send = () => {
    if (answer.kind === 'unavailable') return;
    recorder.keep();
    session.upload(at, answer.kind === 'replying' ? replyTarget(answer) : undefined);
  };
  return (
    <Dialog title="Your recording" width={720} onClose={() => { if (open) recorder.keep(); }} footer={<>
        <Button size="lg" onClick={recorder.forget}>Discard</Button>
        {open ? <>
          <Button size="lg" onClick={recorder.again}>Record again</Button>
          {answer.kind !== 'unavailable' &&
            <Button size="lg" variant="primary" onClick={send}>Send to {group.direct ? nameOf(group.direct.peer) : '#' + channel.name}</Button>}
        </> : <Button size="lg" variant="primary" icon="download" onClick={() => save(file, file.name)}>Download</Button>}
      </>}>
      {!open && <Banner tone="error">You can’t send it to this conversation anymore. Download it to keep it.</Banner>}
      {open && answer.kind === 'unavailable' && <Banner tone="error" action={
        <Button size="sm" onClick={() => session.draft(at, { kind: 'reply', choice: { kind: 'plain' } })}>Cancel reply</Button>
      }>The message you’re answering changed or is gone. Cancel the reply to send.</Banner>}
      {media.note && <Banner tone="info">{media.note}</Banner>}
      <div className="recording-look" style={{ '--width': media.width, '--height': media.height } as CSSProperties}>
        <VideoPlayer file={file} name={file.name} milliseconds={media.milliseconds} />
      </div>
      {open && <p className="quiet"><Audience group={group} file /></p>}
    </Dialog>
  );
}
