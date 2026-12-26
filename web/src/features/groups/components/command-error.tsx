import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import type { CommandView } from '../session/command-control';

/** Why the last command of a control failed, right beside that control. */
export function CommandError({ failure, retry }: Pick<CommandView, 'failure' | 'retry'>) {
  if (!failure) return null;
  return <Banner tone="error" action={retry && <Button size="sm" onClick={retry}>Try again</Button>}>{failure}</Banner>;
}
