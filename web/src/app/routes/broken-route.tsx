import { Button, ButtonLink } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { usePageTitle } from '@/hooks/use-page-title';

/** In place of a page that failed to show, or that does not exist. Inside the
 * shell only the page is replaced, so a call goes on. */
export function BrokenRoute() {
  usePageTitle('Something went wrong');
  return (
    <div className="broken" role="alert">
      <EmptyState icon="warning" level={1} title="Something went wrong" actions={<>
        <ButtonLink variant="primary" size="lg" to="/">Go to Home</ButtonLink>
        <Button size="lg" onClick={() => window.location.reload()}>Reload</Button>
      </>}>This page can’t be shown.</EmptyState>
    </div>
  );
}
