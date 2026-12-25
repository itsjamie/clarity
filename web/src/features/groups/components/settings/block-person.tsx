import { useGroups } from '../../session/groups-context';
import { ConfirmCommand } from '../confirm-command';

/** Asks before blocking someone. */
export function BlockPerson({ code, onClose, onDone }: { code: string; onClose: () => void; onDone?: () => void }) {
  const { nameOf } = useGroups();
  const name = nameOf(code);
  return <ConfirmCommand title={'Block ' + name + '?'} confirm={'Block ' + name} command={{ type: 'block', code }} onClose={onClose} onDone={onDone}
    body="You no longer see each other’s status, direct messages, friend requests or open rooms, and a call you share ends for you both. Groups you share stay visible." />;
}
