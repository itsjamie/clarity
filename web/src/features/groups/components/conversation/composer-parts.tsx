import { IconButton } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import type { GroupSnapshot } from '@/generated/protocol';
import type { resolveReply } from '../../session/channel-machine';
import { useGroups } from '../../session/groups-context';
import { excerptOf } from './jump-machine';
import { usePeople } from './use-people';

interface ReplyRowProps {
  id: string;
  group: GroupSnapshot;
  reply: ReturnType<typeof resolveReply>;
  /** Sending a voice message always closes the microphone, even if the original went away. */
  voice?: boolean;
  onCancel: () => void;
}

/** What the next message answers. The field also reads it when a reply starts. */
export function ReplyRow({ id, group, reply, voice, onCancel }: ReplyRowProps) {
  const { author } = useGroups();
  const { read } = usePeople(group);
  if (reply.kind === 'plain') return null;
  return <div className="composer__extra">
    <Icon name={reply.kind === 'replying' ? 'reply' : 'warning'} size={16} />
    {reply.kind === 'replying'
      ? <span id={id} className="composer__extra-text">Replying to <bdi>{author(group, reply.original.author).name}</bdi>: <bdi className="quiet">
        {excerptOf(read(reply.original.body))}</bdi></span>
      : <span id={id} role="alert" className="composer__missing">
        <span>The message you’re answering changed or is gone.</span>{' '}
        {voice ? 'Sending will post your recording on its own.' : 'Cancel the reply to send.'}
      </span>}
    <IconButton icon="close" label="Cancel reply" size="sm" onClick={onCancel} />
  </div>;
}

/** Who can read what you write here, at the moment you write it. For a file it
 * stays beside a problem, because the next try sends the file too. */
export function Audience({ group, file: files }: { group: GroupSnapshot; file: boolean }) {
  if (group.direct) return files ? 'You both, and whoever runs the server, can open the file for 7 days.' : 'Visible to you both, and to whoever runs the server';
  const name = <bdi>{group.name}</bdi>;
  if (files) return <>Everyone in {name}, now and later, and whoever runs the server, can open the file for 7 days.</>;
  // A narrow pane can wrap a long name.
  return <span className="composer__audience">Visible to everyone in {name}, now and later</span>;
}
