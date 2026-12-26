import type { ComponentPropsWithRef } from 'react';

import { Button, IconButton, type ButtonSize, type ButtonVariant } from '@/components/ui/button';
import type { IconName } from '@/components/ui/icon';
import { Tooltip } from '@/components/ui/tooltip';

import { useWindowFrom } from './use-room-layout';

/** From this window width on every control of a full bar fits with its word. */
const WORDS_FROM = 860;

interface BarButtonProps extends Omit<ComponentPropsWithRef<'button'>, 'children' | 'aria-label' | 'value'> {
  icon: IconName;
  label: string;
  /** What is chosen now. The button shows it in place of its label. */
  value?: string;
  variant?: ButtonVariant;
  size?: ButtonSize;
  pressed?: boolean;
  busy?: boolean;
  shortcut?: string;
  /** One sentence that its word cannot say, in the tooltip. */
  note?: string;
  /** The window width its word needs. Less than usual in a bar with little else in it. */
  wordsFrom?: number;
}

/** A control under the stage or in the header: an icon and its word, or only the icon where words don't fit. */
export function BarButton({
  label, value, shortcut, note, wordsFrom = WORDS_FROM, variant = 'ghost', ...props
}: BarButtonProps) {
  const name = value ? `${label}: ${value}` : label;
  if (!useWindowFrom(wordsFrom)) {
    return <IconButton {...props} variant={variant} label={name} shortcut={shortcut} note={note} />;
  }
  const button = (
    <Button {...props} variant={variant} aria-label={value && name} aria-description={note}>{value ?? label}</Button>
  );
  return note ? <Tooltip label={note} off={props['aria-expanded'] === true}>{button}</Tooltip> : button;
}
