import { useRef, type ReactNode } from 'react';

import { useInviteCopy } from '@/hooks/use-invite-copy';

import { Button, IconButton, type ButtonSize, type ButtonVariant } from './button';
import { TextInput } from './field';
import { PopupPanel } from './popup-panel';

interface CopyButtonProps {
  value: string;
  /** What it does: "Copy link". Its accessible name stays this while the button says "Copied". */
  label: string;
  /** `button` shows the label, or `children` where the label has no room. `icon` shows only an icon,
   * and `text` shows `children`, such as the code itself. */
  look?: 'button' | 'icon' | 'text';
  variant?: ButtonVariant;
  size?: ButtonSize;
  full?: boolean;
  disabled?: boolean;
  /** Lets in whoever has it. Where it has to be copied by hand it is drawn as dots. */
  secret?: boolean;
  children?: ReactNode;
}

/**
 * Copies a value and says so for two seconds. Where the browser refuses, it offers the value
 * selected, ready to copy by hand.
 */
export function CopyButton(props: CopyButtonProps) {
  // A fresh start for each value, so a late answer never confirms another one.
  return <CopyValue key={props.value} {...props} />;
}

function CopyValue({
  value, label, look = 'button', variant, size, full, disabled, secret, children,
}: CopyButtonProps) {
  const { copy, write, dismiss } = useInviteCopy();
  const button = useRef<HTMLButtonElement>(null);
  const copied = copy.kind === 'copied';
  const control = { ref: button, disabled, onClick: () => void write(value) };
  return (
    <span className={full ? 'ui-copy ui-copy--full' : 'ui-copy'}>
      {look === 'button' && (
        <Button {...control} aria-label={label} icon={copied ? 'check' : 'copy'} variant={variant} size={size} full={full}>
          <Swap shown={copied} first={children ?? label} second="Copied" />
        </Button>
      )}
      {look === 'icon' && (
        <IconButton {...control} label={label} icon={copied ? 'check' : 'copy'} variant={variant} size={size} />
      )}
      {look === 'text' && (
        <button {...control} type="button" tabIndex={0} aria-label={label} className="ui-copy__text">
          <Swap shown={copied} first={children} second="Copied" />
        </button>
      )}
      <span role="status" className="sr-only">{copied && 'Copied to clipboard'}</span>
      {copy.kind === 'manual' && button.current && (
        <PopupPanel
          role="dialog"
          aria-label={label}
          className="ui-popover ui-copy__manual"
          anchor={button.current}
          origin={button.current}
          side="bottom"
          align="start"
          entry={(panel) => panel.querySelector('input')}
          onClose={dismiss}
        >
          <p>This browser doesn’t allow copying here. Copy the selected text yourself.</p>
          <TextInput
            readOnly
            mono
            className={secret ? 'ui-copy__secret' : undefined}
            value={value}
            aria-label="Text to copy"
            autoComplete="off"
            spellCheck={false}
            onFocus={(event) => event.currentTarget.select()}
          />
        </PopupPanel>
      )}
    </span>
  );
}

/** Two texts in one place. A long first one keeps its width while the second shows. */
function Swap({ shown, first, second }: { shown: boolean; first: ReactNode; second: ReactNode }) {
  return (
    <span className="ui-swap" data-shown={shown ? 'second' : 'first'}>
      <span>{first}</span>
      <span>{second}</span>
    </span>
  );
}
