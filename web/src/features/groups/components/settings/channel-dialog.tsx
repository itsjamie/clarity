import { useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Field, TextInput } from '@/components/ui/field';
import { Segmented } from '@/components/ui/segmented';
import type { ChannelKind, GroupSnapshot } from '@/generated/protocol';
import { useCommand, useGroups, useGroupsSession } from '../../session/groups-context';

const kinds = [
  { value: 'text', label: 'Text', icon: 'hash' }, { value: 'voice', label: 'Voice', icon: 'speaker' },
] as const;

/** Adds a channel. A new text channel opens at once. */
export function ChannelDialog({ group, kind: initial, onClose }: { group: GroupSnapshot; kind: ChannelKind; onClose: () => void }) {
  const session = useGroupsSession();
  const { go } = useGroups();
  const { busy, failure, run, clear } = useCommand();
  const [kind, setKind] = useState(initial);
  const [name, setName] = useState('');
  // The button that opened this already chose the type.
  const field = useRef<HTMLInputElement>(null);
  async function submit() {
    const groupId = group.id;
    const before = new Set(group.channels.map(channel => channel.id));
    if (!await run({ type: 'createChannel', groupId, name: name.trim(), kind })) return;
    onClose();
    const created = session.getSnapshot().roster.find(item => item.id === groupId)?.channels.find(channel => !before.has(channel.id));
    if (created?.kind === 'text') go({ kind: 'conversation', groupId, channelId: created.id });
  }
  return (
    <Dialog title="Add a channel" subtitle={'In ' + group.name} onClose={onClose} initialFocus={field} footer={<>
      <Button size="lg" onClick={onClose}>Cancel</Button>
      <Button size="lg" variant="primary" busy={busy} disabled={!name.trim()} onClick={() => void submit()}>Add channel</Button>
    </>}>
      <Segmented label="Type" value={kind} options={kinds} onChange={setKind} />
      <Field label="Channel name" error={failure}>
        {control => <TextInput {...control} ref={field} value={name} maxLength={48} autoComplete="off" spellCheck={false}
          onChange={event => {
            setName(event.target.value);
            clear();
          }} />}
      </Field>
    </Dialog>
  );
}
