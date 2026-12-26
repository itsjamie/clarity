import { LinkPage } from '@/features/shell/components/link-page';
import { useLinkCode } from './use-link-code';

export function LinkRoute() {
  const { visit, code } = useLinkCode('device');
  return <LinkPage key={visit} code={code} />;
}
