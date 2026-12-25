import { Switch } from '@/components/ui/switch';

/** Asks whoever shares the screen for less. */
export function SaveBandwidth({ on, onChange }: { on: boolean; onChange: (on: boolean) => void }) {
  return <Switch label="Save bandwidth" description="A smaller picture, for a slow connection." checked={on} onChange={onChange} />;
}
