import { CopyButton } from '@/components/ui/copy-button';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { StatusPill } from '@/components/ui/status-pill';
import { Switch } from '@/components/ui/switch';
import { useSessionState } from '@/hooks/use-session-state';
import type { IdentityStatus } from '@/lib/identity/identity-store';
import type { PresenceStatus } from '@/lib/presence/presence-client';
import { identityStore, presenceStore } from '@/lib/presence/presence-service';
import { defaultServerUrl } from '@/lib/settings/server-url';
import { useAppSettings } from '../use-app-settings';

export function ServerSection() {
  const identity = useSessionState(identityStore);
  const presence = useSessionState(presenceStore);
  const [settings, update] = useAppSettings();
  const { tone, label } = connection(presence.status, identity.status);
  return <>
    <p className="quiet">Where your groups, friends and rooms meet. To use another server, open Clarity Share at its address.</p>
    <SettingsGroup>
      <SettingsRow title="Server address" description={<code className="key">{defaultServerUrl()}</code>}>
        <span role="status"><StatusPill tone={tone}>{label}</StatusPill></span>
      </SettingsRow>
      <Switch label="Always relay through my server" checked={settings.forceRelay} onChange={forceRelay => update({ forceRelay })}
        description="Hides your IP address from the people in a room, from the next room on. Adds delay and uses your server’s bandwidth." />
    </SettingsGroup>
    {identity.status === 'ready' && <SettingsGroup title="For whoever runs the server"
      description="They set GROUPS_CREATOR_KEY to your public key to let you create groups.">
      <SettingsRow title="Your public key" description={<code className="key">{identity.publicKeyBase64}</code>}>
        <CopyButton label="Copy public key" value={identity.publicKeyBase64} />
      </SettingsRow>
    </SettingsGroup>}
  </>;
}

function connection(presence: PresenceStatus, identity: IdentityStatus): { tone: 'success' | 'warning' | 'danger'; label: string } {
  if (identity === 'unsupported') return { tone: 'danger', label: 'This browser can’t keep a profile' };
  switch (presence) {
    case 'ready': return { tone: 'success', label: 'Connected' };
    case 'reconnecting': return { tone: 'warning', label: 'Reconnecting…' };
    case 'connecting': case 'authenticating': case 'idle': return { tone: 'warning', label: 'Connecting…' };
    case 'failed': return { tone: 'danger', label: 'The server refused the connection' };
    case 'closed': return { tone: 'danger', label: 'Not connected' };
  }
}
