import { JoinPage } from '@/features/shell/components/join-page';
import { useLinkCode } from './use-link-code';

export function JoinRoute() {
  const { visit, code } = useLinkCode('group');
  return <JoinPage key={visit} code={code} />;
}
