import type { ReactNode } from 'react';
import { ConfirmDialog } from '@/components/ui/dialog';
import { useCommand } from '../session/groups-context';
import type { LocalCommand } from '../session/groups-machine';

/** Asks before one command, runs it, and stays open to say why it failed. */
export function ConfirmCommand({ title, body, confirm, danger = true, command, onClose, onDone }: {
  title: string; body: ReactNode; confirm: string; danger?: boolean; command: LocalCommand;
  onClose: () => void;
  /** Runs after it worked and the question is gone. */
  onDone?: () => void;
}) {
  const { busy, failure, run } = useCommand();
  return <ConfirmDialog title={title} body={body} confirm={confirm} danger={danger} busy={busy} error={failure}
    onCancel={onClose} onConfirm={() => void run(command).then(done => {
      if (!done) return;
      onClose();
      onDone?.();
    })} />;
}
