import { CopyButton } from '@/components/ui/copy-button';
import { StepTitle } from './welcome';

/** Stands in for what a link opens where the browser cannot keep a profile. */
export function OtherBrowser({ title, link }: { title: string; link: string }) {
  return (
    <div className="first-run__step">
      <StepTitle title={title}>This one can’t keep a profile, because it’s too old or blocks site data. Copy the link, and open it in a recent Chrome, Edge, Firefox or Safari.</StepTitle>
      <CopyButton secret full size="lg" variant="primary" label="Copy link" value={link} />
    </div>
  );
}
