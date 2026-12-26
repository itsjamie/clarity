import { CopyButton } from '@/components/ui/copy-button';
import { Skeleton } from '@/components/ui/spinner';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';

/** Your friend code, ready to send. */
export function FriendCode() {
  const { friendCode } = useSessionState(identityStore);
  return (
    <div className="friend-code">
      {friendCode ? <span className="friends-code">{friendCode}</span> : <Skeleton rows={1} />}
      <CopyButton label="Copy friend code" value={friendCode ?? ''} disabled={!friendCode}>Copy</CopyButton>
    </div>
  );
}
