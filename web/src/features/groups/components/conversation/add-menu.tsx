import { IconButton } from '@/components/ui/button';
import { Menu, MenuItem } from '@/components/ui/menu';

interface AddMenuProps {
  onFile: () => void;
  /** Without it, this device or the server has no voice messages. */
  onVoice?: () => void;
  /** Without it, this device cannot record its screen, or the server takes no videos. */
  onScreen?: () => void;
  /** A file waits to be sent, and there is room for one. */
  full: boolean;
  /** A file is on its way, or a recording has the place of one. */
  disabled: boolean;
  /** Someone records the screen, for this conversation or another one. */
  filming?: boolean;
}

/** What can go into a conversation beside text. Where that is only a file, the
 * button asks for one at once. */
export function AddMenu({ onFile, onVoice, onScreen, full, disabled, filming = false }: AddMenuProps) {
  if (!onVoice && !onScreen) return <IconButton icon="plus" label="Attach a file" disabled={disabled} onClick={onFile} />;
  const recording = { disabled: full, note: full ? 'Send or remove your file first' : undefined };
  const busy = filming ? 'You’re recording your screen' : undefined;
  return <Menu side="top" trigger={props => <IconButton {...props} icon="plus" label="Attach or record" note={disabled ? busy : undefined} disabled={disabled} />}>
    <MenuItem icon="attach" onSelect={onFile}>Attach a file</MenuItem>
    {onVoice && <MenuItem {...recording} icon="mic" onSelect={onVoice}>Record a voice message</MenuItem>}
    {onScreen && <MenuItem disabled={full || filming} note={recording.note ?? busy} icon="share-screen" onSelect={onScreen}>Record your screen</MenuItem>}
  </Menu>;
}
