import { useNavigate } from 'react-router-dom';
import { Avatar } from '@/components/ui/avatar';
import { IconButton } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { Icon } from '@/components/ui/icon';
import { useLive } from '@/features/groups/session/live-context';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { shortcutKeys } from '../lib/shortcut-keys';

/** Who you are here, always at the foot of the sidebar. */
export function YouCard() {
  const { displayName, friendCode } = useSessionState(identityStore);
  const { presence, untold } = useLive();
  const navigate = useNavigate();
  const name = displayName?.trim() || 'You';
  return (
    <div className="you-card" role="group" aria-label="You">
      <Avatar name={name} size={32} presence={presence ? 'online' : untold ? 'offline' : 'none'} />
      <span className="you-card__text">
        <strong><bdi>{name}</bdi></strong>
        {friendCode && <CopyButton look="text" label="Copy friend code" value={friendCode}>
          {friendCode}<Icon name="copy" size={13} />
        </CopyButton>}
      </span>
      <IconButton icon="settings" label="Settings" shortcut={shortcutKeys('settings')} onClick={() => void navigate('/settings')} />
    </div>
  );
}
