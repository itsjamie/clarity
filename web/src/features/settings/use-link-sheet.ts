import { useEffect, useReducer } from 'react';
import { explain } from '@/features/groups/session/errors';
import { useGroupsSession, useSend } from '@/features/groups/session/groups-context';
import type { Notice } from '@/features/groups/session/groups-machine';
import { linkSheetTransition, waitingCode } from './link-sheet-machine';

/** Nobody tells when a device is linked, so this asks as long as one can come in. */
const ASK_AGAIN_MS = 3_000;

/** The sheet for one more device, for the section that shows the list of them.
 * That section keeps it, so the code stays while the sheet is closed. */
export function useLinkSheet(notice: Notice) {
  const session = useGroupsSession();
  const send = useSend();
  const [sheet, dispatch] = useReducer(linkSheetTransition, { kind: 'closed' });

  const listed = notice.kind === 'devices' ? notice : undefined;
  const devices = listed?.devices;
  const link = listed?.link;
  useEffect(() => { if (devices) dispatch({ kind: 'listed', devices, link }); }, [devices, link]);

  const ticket = sheet.kind === 'asking' ? sheet.ticket : undefined;
  useEffect(() => {
    if (!ticket) return;
    const command = { type: 'issueDeviceLink' } as const;
    void send(command).then(outcome => {
      if (!outcome) return;
      const { notice: now } = session.getSnapshot();
      if (outcome.kind !== 'done') dispatch({ kind: 'failed', ticket, problem: explain(command, outcome) });
      else if (now.kind === 'devices' && now.issued) dispatch({ kind: 'issued', ticket, code: { id: now.issued.id, text: now.issued.code } });
    });
  }, [send, session, ticket]);

  const waiting = waitingCode(sheet);
  useEffect(() => {
    if (!waiting) return;
    let asking = false;
    const look = async () => {
      if (asking || document.visibilityState !== 'visible') return;
      asking = true;
      await session.send({ type: 'listDevices' });
      asking = false;
    };
    const again = () => void look();
    const poll = window.setInterval(again, ASK_AGAIN_MS);
    document.addEventListener('visibilitychange', again);
    return () => {
      window.clearInterval(poll);
      document.removeEventListener('visibilitychange', again);
    };
  }, [waiting, session]);

  return {
    sheet,
    open: () => dispatch({ kind: 'open', ticket: Symbol() }),
    again: () => dispatch({ kind: 'again', ticket: Symbol() }),
    close: () => dispatch({ kind: 'close' }),
  };
}
