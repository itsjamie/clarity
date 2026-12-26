import type { ReactNode, Ref } from 'react';

import { IconButton } from './button';
import { ignoreSecondPress } from './second-press';

interface MessageBoxProps {
  ref?: Ref<HTMLDivElement>;
  /** What goes along with the message, such as a file. */
  above?: ReactNode;
  /** There is something to send, so there is a button for it. With `soon` it has its place already. */
  ready: boolean | 'soon';
  /** A bare `TextArea`. Left of it stands what adds a file, and right of it what else can go into a
   * message, such as emoji. */
  children: ReactNode;
}

/** Where someone writes a message. "Send" submits the form around it. */
export function MessageBox({ ref, above, ready, children }: MessageBoxProps) {
  return (
    <div ref={ref} className="ui-message-box">
      {above}
      <div className="ui-message-box__row">
        {children}
        {ready && (
          <IconButton
            type="submit"
            icon="arrow-up"
            label="Send"
            variant="primary"
            disabled={ready === 'soon'}
            // A press leaves the focus in the field, so an on-screen keyboard stays open.
            onMouseDown={(event) => event.preventDefault()}
            // It goes away with what it sent, and what stood beside it moves under the pointer.
            onClick={(event) => { if (event.detail > 0) ignoreSecondPress(event); }}
          />
        )}
      </div>
    </div>
  );
}
