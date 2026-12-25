import { useEffect, useState } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { CopyCode } from '@/components/ui/copy-code';
import { Icon } from '@/components/ui/icon';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { ConfirmCommand } from '@/features/groups/components/confirm-command';
import { GroupsNeeded } from '@/features/groups/components/groups-needed';
import { OneField } from '@/features/groups/components/one-field';
import { isDeviceKey } from '@/features/groups/session/account-machine';
import { useGroups, useGroupsSession } from '@/features/groups/session/groups-context';
import { hasMembership } from '@/features/groups/session/groups-machine';
import { usePrivateList } from '../use-private-list';

/** A way back to your groups after losing the device that has them. The code
 * shows once, and leaving this section hides it. */
export function RecoverySection() {
  const session = useGroupsSession();
  const { account, roster, known, notice } = useGroups();
  const member = hasMembership(roster);
  const [issuing, issue] = useState(false);
  const [code, setCode] = useState('');
  const [recovering, recover] = useState(false);
  const [recovered, setRecovered] = useState(false);
  // Whoever entered the account code, because recovering was cut off, manages it.
  usePrivateList('listDevices', account.kind === 'linked' && member);
  useEffect(() => () => session.dismissNotice(), [session]);
  if (account.kind === 'none') return <Banner tone="warning">This browser keeps no profile, so it can’t use groups.</Banner>;
  // Nothing else is on the page until these are safe. The question goes first: a
  // code whose question is gone too early counts as one that nobody looks at.
  if (notice.kind === 'recovery' && !issuing) return <Fresh token={notice.token} account={account.kind === 'own' ? account.publicKey : account.primary} onSaved={session.dismissNotice} />;
  const manages = account.kind === 'own' || account.kind === 'recovered';
  return <>
    <p className="quiet">Keep your groups when you lose this device.</p>
    {recovered && <Banner tone="info">You have the account back. Make a new recovery code, and link your other devices again.</Banner>}
    <GroupsNeeded rows={2} />
    {known && <SettingsGroup>
      {manages && member ? <SettingsRow leading={<Icon name="key" size={18} />} title="Recovery code" description="Brings your groups to a new device when you lose this one. A new code replaces the last one at once.">
        <Button onClick={() => issue(true)}>Make a new code</Button>
      </SettingsRow> : <SettingsRow leading={<Icon name="key" size={18} />} title="Recovery code" description={manages
        ? 'Join a group or accept a direct message first. Until then there is nothing to bring back.' : 'Only the device these groups belong to can make one.'} />}
    </SettingsGroup>}
    {account.kind === 'own' ? <SettingsGroup title="Recover an account here"
      description="This device takes over the account. Its other devices lose access, and invitations it sent stop working. Your friends stay those of this device.">
      <OneField bare="key" label="Recovery code you saved" placeholder="Recovery code" action="Recover" secret mono maxLength={256} value={code} onChange={setCode} onSubmit={saved => {
        if (!isDeviceKey(saved)) return recover(true);
        session.select('linked', saved);
        setCode('');
      }} />
    </SettingsGroup> : <p className="quiet">To recover another account here, go back to this device’s own groups under Linked devices first.</p>}
    {issuing && <ConfirmCommand danger={false} title="Make a new recovery code?" confirm="Make new code" command={{ type: 'issueRecovery' }}
      body="A code you saved before stops working at once." onClose={() => issue(false)} />}
    {recovering && <ConfirmCommand title="Recover this account?" confirm="Recover account" command={{ type: 'recover', token: code.trim() }}
      body="This device takes over the account. Its linked devices lose access, and invitations it sent stop working."
      onDone={() => setRecovered(true)}
      // A secret does not stay on screen when the answer is no.
      onClose={() => {
        recover(false);
        setCode('');
      }} />}
  </>;
}

/** The button that asked for the code is gone, so the keyboard goes on with copying. */
function startHere(page: HTMLElement | null) {
  page?.querySelector('button')?.focus();
}

/** A new recovery code, which nobody can see again. */
function Fresh({ token, account, onSaved }: { token: string; account: string; onSaved: () => void }) {
  return (
    <div ref={startHere}>
      <SettingsGroup title="Save these now">
        <SettingsRow title="Recovery code" description="Anyone with this code can take over your account. It works once, and you won’t see it here again."
          below={<CopyCode secret label="Recovery code" copy="Copy recovery code" value={token} variant="primary" />} />
        <SettingsRow title="Account code" description="You need it only if recovering is cut off halfway. Enter it in place of the recovery code then."
          below={<CopyCode label="Account code" copy="Copy account code" value={account} />} />
        <SettingsRow title="Keep both somewhere safe and offline" description="Clear your clipboard after you saved them.">
          <Button onClick={onSaved}>I saved them</Button>
        </SettingsRow>
      </SettingsGroup>
    </div>
  );
}
