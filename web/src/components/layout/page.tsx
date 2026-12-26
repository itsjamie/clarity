import type { ReactNode } from 'react';

import type { IconName } from '@/components/ui/icon';
import { PaneHeader } from '@/components/ui/pane-header';
import { usePageTitle } from '@/hooks/use-page-title';
import { usePaneFocus } from '@/hooks/use-pane-focus';

interface PageProps {
  title: string;
  /** Where the page belongs, such as the group of its settings. */
  context?: string;
  icon?: IconName;
  /** Phones show one level at a time. */
  onBack?: () => void;
  busy?: boolean;
  /** Buttons at the end of the header. */
  actions?: ReactNode;
  children: ReactNode;
}

/** A page of the shell: a header that stays, and one readable column that
 * scrolls. */
export function Page({ title, context, icon, onBack, busy, actions, children }: PageProps) {
  usePageTitle(title, context);
  const heading = usePaneFocus();
  return (
    <section className="page" aria-label={title}>
      <PaneHeader title={title} icon={icon} meta={context} onBack={onBack} busy={busy} titleRef={heading}>{actions}</PaneHeader>
      <div className="page__scroll"><div className="page__column">{children}</div></div>
    </section>
  );
}
