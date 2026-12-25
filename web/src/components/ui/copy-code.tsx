import type { ButtonVariant } from './button';
import { CopyButton } from './copy-button';

interface CopyCodeProps {
  /** What the code is: "Recovery code". */
  label: string;
  /** What the button does: "Copy recovery code". */
  copy: string;
  value: string;
  variant?: ButtonVariant;
  /** Lets in whoever has it. */
  secret?: boolean;
}

/** A code that is too long to type, whole, with the button that copies it. */
export function CopyCode({ label, copy, value, variant, secret }: CopyCodeProps) {
  return (
    <div className="ui-copy-code" role="group" aria-label={label}>
      <code>{value}</code>
      <CopyButton label={copy} value={value} variant={variant} secret={secret} />
    </div>
  );
}
