import { useState } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Icon } from '@/components/ui/icon';
import { NavRow } from '@/components/ui/nav-row';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { Skeleton } from '@/components/ui/spinner';
import { StatusPill } from '@/components/ui/status-pill';
import { CommandError } from '@/features/groups/components/command-error';
import { ConfirmCommand } from '@/features/groups/components/confirm-command';
import { GroupsNeeded } from '@/features/groups/components/groups-needed';
import { OneField } from '@/features/groups/components/one-field';
import { RowList } from '@/features/groups/components/settings/row-list';
import { lostAccess } from '@/features/groups/session/connection-machine';
import { readDeviceCode } from '@/features/groups/session/device-code-text';
import { noLinks } from '@/features/groups/session/errors';
import { useCommand, useGroups, useGroupsSession } from '@/features/groups/session/groups-context';
import { hasMembership, type LinkedDevice } from '@/features/groups/session/groups-machine';
import { useSessionState } from '@/hooks/use-session-state';
import { identityStore } from '@/lib/presence/presence-service';
import { useDeviceCodes } from '../use-device-codes';
import { useLinkSheet } from '../use-link-sheet';
import { usePrivateList } from '../use-private-list';
import { LinkDevice } from './link-device';

/** As many as an account can have beside its first one. */
const FULL = 8;

/** Which devices use the groups of this one, or which device's groups this one
 * uses. Friends and rooms always belong to this device. */
export function DevicesSection() {
  const { account, connection, known, links, roster } = useGroups();
  if (account.kind === 'none') return <Banner tone="warning">This browser keeps no profile, so it can’t use groups.</Banner>;
  const own = account.kind === 'own';
  const manages = own || account.kind === 'recovered';
  const member = hasMembership(roster);
  const out = lostAccess(connection);
  return <>
    <p className="quiet">Use the same groups on more than one device.{own && links && !member && ' Once you’re in a group, you can link your other devices here.'}</p>
    {own ? out ? <Recovered /> : <GroupsNeeded rows={2} /> : <Borrowed out={out} />}
    {member && manages && <Access />}
    {known && !links ? manages && <p className="quiet">{noLinks}</p> : (own || out) && <Borrow member={member} />}
  </>;
}

/** The devices of this account. The server answers only the one that manages
 * it, and from then on the account is no longer a linked one. */
function Access() {
  const { links } = useGroups();
  const { deviceLabel, friendCode } = useSessionState(identityStore);
  const { notice, busy, failure, retry } = usePrivateList('listDevices');
  const devices = notice.kind === 'devices' ? notice.devices : undefined;
  const codes = useDeviceCodes(devices?.map(({ publicKey }) => publicKey) ?? []);
  const { open, ...sheet } = useLinkSheet(notice);
  const [asked, ask] = useState<LinkedDevice>();
  const nameOf = ({ publicKey, name }: LinkedDevice) => name ?? codes.get(publicKey) ?? '';
  const full = devices && devices.length >= FULL;
  return <>
    <RowList title="Devices with access">
      <NavRow icon="device" label={deviceLabel} caption={<code>{friendCode}</code>} status={<StatusPill>This device</StatusPill>} />
      {devices?.filter(({ publicKey }) => codes.has(publicKey)).map(device => <div key={device.publicKey} className="row-card__item">
        <NavRow icon="device" label={nameOf(device)} caption={device.name && <code>{codes.get(device.publicKey)}</code>}
          status={<Button size="sm" aria-label={'Remove ' + nameOf(device)} onClick={() => ask(device)}>Remove</Button>} />
      </div>)}
      {!devices && busy && <Skeleton rows={1} />}
      <CommandError failure={failure} retry={retry} />
    </RowList>
    {links && <SettingsGroup>
      <SettingsRow leading={<Icon name="link" size={18} />} title={full ? 'You can’t link more devices' : 'Add a phone or another computer'}
        description={full ? 'This is as many as you can have. Remove one first.' : 'It gets your groups and direct messages.'}>
        <Button variant="primary" disabled={!devices || full} onClick={open}>Link a device</Button>
      </SettingsRow>
    </SettingsGroup>}
    <LinkDevice {...sheet} codeOf={key => codes.get(key)} />
    {asked && <ConfirmCommand title={'Remove ' + nameOf(asked) + '?'} confirm="Remove device" command={{ type: 'revokeDevice', publicKey: asked.publicKey }}
      // Several devices can have the same name.
      body={(asked.name && codes.has(asked.publicKey) ? 'Its friend code is ' + codes.get(asked.publicKey) + '. ' : '') + 'It loses access to your groups and direct messages at once.'} onClose={() => ask(undefined)} />}
  </>;
}

/** Another device took over the account of this one. */
function Recovered() {
  return <SettingsGroup><SettingsRow leading={<Icon name="warning" size={18} />} title="This device can’t open its own groups any more"
    description="Another device recovered its account. Before you link this one to it, replace your identity under Profile." /></SettingsGroup>;
}

const staying = 'Your friends and your online status stay those of this device.';
const switching = 'Switching ends your call and clears what you were typing.';

/** Groups come from another account than the one of this device. */
function Borrowed({ out }: { out: boolean }) {
  const session = useGroupsSession();
  const { account, known } = useGroups();
  // Whoever entered the account code, because recovering was cut off, manages
  // it. Only the server knows, and the account changes once it says so.
  usePrivateList('listDevices', account.kind === 'linked' && known);
  const primary = 'primary' in account ? account.primary : undefined;
  const code = useDeviceCodes(primary ? [primary] : []).get(primary ?? '');
  const recovered = account.kind === 'recovered';
  const [leaving, leave] = useState(false);
  return <>
    <SettingsGroup title="This device" description={(recovered || out ? '' : 'Only the other device can link and remove devices. ') + staying + ' ' + switching}>
      <SettingsRow leading={<Icon name={out ? 'warning' : 'link'} size={18} />} description={code && <code>{code}</code>}
        title={out ? 'The other device removed this one' : recovered ? 'Uses the account you recovered' : 'Uses the groups of another device'}>
        <Button onClick={recovered && !out ? () => leave(true) : session.selectOwn}>Use this device’s own groups</Button>
      </SettingsRow>
    </SettingsGroup>
    {leaving && <ConfirmDialog danger title="Use this device’s own groups?" confirm="Use own groups"
      body="Only a recovery code brings the recovered account back to this device. If you don’t have one, make it first under Account recovery."
      onCancel={() => leave(false)} onConfirm={session.selectOwn} />}
    {!known && !out && <GroupsNeeded rows={2} />}
  </>;
}

/** The way to the groups of another device. */
function Borrow({ member }: { member: boolean }) {
  const { busy, failure, run, clear } = useCommand();
  const [text, setText] = useState('');
  const [mistake, setMistake] = useState<string>();
  return (
    <SettingsGroup title="Use the groups of another device" description={staying + ' You can switch back at any time.' + (member ? ' ' + switching : '')}>
      <OneField bare="link" label="Code from the other device" action="Link this device" mono maxLength={2048} value={text} busy={busy} error={mistake ?? failure}
        onChange={value => {
          setText(value);
          setMistake(undefined);
          clear();
        }} onSubmit={value => {
          const read = readDeviceCode(value);
          if ('code' in read) void run({ type: 'redeemDeviceLink', code: read.code }).then(done => { if (done) setText(''); });
          else setMistake(read.problem);
        }} />
    </SettingsGroup>
  );
}
