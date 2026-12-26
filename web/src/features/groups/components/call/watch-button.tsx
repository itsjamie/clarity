import type { ComponentProps } from 'react';
import { Button } from '@/components/ui/button';
import { Menu, MenuGroup, MenuItem } from '@/components/ui/menu';
import { useGroups } from '../../session/groups-context';
import type { Offer } from './offer';

/** Watches a screen that someone shares, which is always your own choice. While
 * you watch as many as you can, it asks first which of them makes room. */
export function WatchButton({ offer: { instead }, onWatch, align, variant, ...look }: {
  offer: Extract<Offer, { kind: 'watch' }>; onWatch: (instead?: string) => void;
} & Pick<ComponentProps<typeof Menu>, 'align'> & Pick<ComponentProps<typeof Button>, 'size' | 'variant' | 'icon' | 'aria-label' | 'children'>) {
  const { nameOf } = useGroups();
  if (instead.length === 0) return <Button {...look} variant={variant} onClick={() => onWatch()} />;
  return <Menu align={align} trigger={props => <Button {...props} {...look} />}>
    <MenuGroup label="You're watching four screens. Choose one to replace.">
      {instead.map(({ id, name }) => <MenuItem key={id} icon="eye-off" onSelect={() => onWatch(id)}>{nameOf(name)}</MenuItem>)}
    </MenuGroup>
  </Menu>;
}
