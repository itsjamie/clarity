import { useId, type ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { Dialog } from '@/components/ui/dialog';
import { focusTitle } from '@/components/ui/focus';
import { Icon, type IconName } from '@/components/ui/icon';
import { QrCode } from '@/components/ui/qr-code';
import { Spinner } from '@/components/ui/spinner';
import { shownDeviceCode, writeAppLink } from '@/lib/rooms/app-link';
import type { LinkSheet } from '../link-sheet-machine';
import type { useLinkSheet } from '../use-link-sheet';

type Props = Omit<ReturnType<typeof useLinkSheet>, 'open'> & {
  /** What to call a device that has no name. */
  codeOf: (publicKey: string) => string | undefined;
};

/** Shows a code that lets one more device use these groups, and notices when
 * that device is there. */
export function LinkDevice({ sheet, again, close, codeOf }: Props) {
  const said = useId();
  if (sheet.kind === 'closed') return null;
  const code = sheet.kind === 'showing' && sheet.code.text;
  const link = code && writeAppLink({ kind: 'device', origin: window.location.origin, code });
  const over = sheet.kind === 'failed' || sheet.kind === 'ended';
  return (
    <Dialog title="Link a device" onClose={close}>
      <div className="link-device">
        <div className="link-device__card">
          {link ? <QrCode text={link} label="QR code for linking a device" />
            : sheet.kind === 'linked' ? <Icon name="check" size={40} />
            : sheet.kind === 'asking' && <Spinner size={24} />}
          {/* Always there, because a screen reader only reads what changes in it. */}
          <p id={said} role="status" className={over || sheet.kind === 'linked' ? undefined : 'sr-only'}>{words(sheet, codeOf)}</p>
          {over && <Button ref={takeFocus} variant="primary" aria-describedby={said} onClick={event => {
            focusTitle(event.currentTarget);
            again();
          }}>{sheet.kind === 'failed' ? 'Try again' : 'New code'}</Button>}
        </div>
        {sheet.kind === 'linked' ? <Button ref={takeFocus} full size="lg" variant="primary" aria-describedby={said} onClick={close}>Done</Button> : <>
          <div className="link-device__code">
            <code>{code ? <Halves code={code} /> : '\u00a0'}</code>
            <CopyButton secret label="Copy link" value={link || ''} disabled={!link} />
          </div>
          <ul>
            <Way icon="phone">On a phone, scan this with the camera.</Way>
            <Way icon="monitor">On a computer, open Clarity Share there, go to Settings, Linked devices, and enter the code.</Way>
            <Way icon="clock">It works once, for 10 minutes.</Way>
          </ul>
          <p className="quiet">That device can read your direct messages and do everything you can in your groups. You can remove it here at any time.</p>
        </>}
      </div>
    </Dialog>
  );
}

function words(sheet: Exclude<LinkSheet, { kind: 'closed' }>, codeOf: Props['codeOf']): ReactNode {
  switch (sheet.kind) {
    case 'asking': return 'Making a code';
    case 'showing': return 'The code is ready.';
    case 'failed': return sheet.problem;
    case 'ended': return 'This code no longer works.';
    case 'linked': return <><bdi>{sheet.device.name ?? codeOf(sheet.device.publicKey) ?? 'The other device'}</bdi> is linked.</>;
  }
}

/** Large text on a small phone breaks the code only between its halves. */
function Halves({ code }: { code: string }) {
  const [first, second] = shownDeviceCode(code).split('-');
  return <>{first}-<wbr />{second}</>;
}

/** For the button that takes the place of what had the keyboard. */
function takeFocus(button: HTMLButtonElement | null) { button?.focus(); }

function Way({ icon, children }: { icon: IconName; children: ReactNode }) {
  return <li><Icon name={icon} size={18} /><span>{children}</span></li>;
}
