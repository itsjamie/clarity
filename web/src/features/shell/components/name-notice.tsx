import { Banner } from '@/components/ui/banner';
import { Button, ButtonLink } from '@/components/ui/button';
import { useSessionState } from '@/hooks/use-session-state';
import { shareableName } from '@/lib/identity/profile-name';
import { identityStore } from '@/lib/presence/presence-service';

/** Names used to stay on the device. Whoever chose one back then reads once that this has changed. */
export function NameNotice() {
  const { displayName, nameExplained } = useSessionState(identityStore);
  const name = shareableName(displayName ?? '');
  if (nameExplained || !name) return null;
  const done = () => identityStore.explainName();
  return (
    <Banner tone="info" action={<>
      <Button size="sm" onClick={done}>OK</Button>
      <ButtonLink size="sm" to="/settings/profile" onClick={done}>Change name</ButtonLink>
    </>}>Friends and people in your groups now see your name, <bdi>{name}</bdi>.</Banner>
  );
}
