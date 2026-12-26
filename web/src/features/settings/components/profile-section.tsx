import { useReducer, useState } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { CopyButton } from '@/components/ui/copy-button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { TextInput } from '@/components/ui/field';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { useSessionState } from '@/hooks/use-session-state';
import { MAX_PROFILE_NAME_CHARS } from '@/lib/identity/profile-name';
import { identityStore } from '@/lib/presence/presence-service';
import { isComposing } from '@/utils/composition';
import { replaceTransition } from '../replace-identity-machine';

export function ProfileSection() {
  const { displayName, deviceLabel, friendCode, ...identity } = useSessionState(identityStore);
  return <>
    <p className="quiet">The name and code that other people know you by. A friend code lets nobody into your groups or rooms.</p>
    <SettingsGroup>
      {friendCode && <SettingsRow leading={<Avatar name={displayName || friendCode} size={40} />} title={displayName ? <bdi>{displayName}</bdi> : 'No name yet'} description={<code>{friendCode}</code>}>
        <CopyButton label="Copy friend code" value={friendCode} />
      </SettingsRow>}
      <NameRow optional title="Display name" description="Friends and people in your groups and rooms see this name." value={displayName ?? ''}
        maxLength={MAX_PROFILE_NAME_CHARS} onSave={name => identityStore.setDisplayName(name)} />
      <NameRow title="Device name" description="Only you see it, under Linked devices." value={deviceLabel}
        maxLength={48} onSave={name => identityStore.setDeviceLabel(name)} />
    </SettingsGroup>
    {identity.status === 'ready' && <Identity publicKey={identity.publicKeyBase64} />}
  </>;
}

/** Saves when you leave the field or press Enter, and says so if it can't. Only
 * an optional name can be emptied: that is how someone takes their name back
 * from their groups. */
function NameRow({ title, description, value, maxLength, optional = false, onSave }: {
  title: string; description: string; value: string; maxLength: number; optional?: boolean; onSave: (value: string) => void;
}) {
  const [edit, setEdit] = useState<{ text: string; refused?: true }>();
  const save = () => {
    if (!edit) return;
    const name = edit.text.trim();
    try {
      if (name !== value && (name || optional)) onSave(name);
      setEdit(undefined);
    } catch {
      setEdit({ text: edit.text, refused: true });
    }
  };
  return (
    <SettingsRow title={title} description={description} below={edit?.refused && <Banner tone="error">This browser couldn’t save the name. Check that it may store data, and try again.</Banner>}>
      {control => <TextInput {...control} value={edit?.text ?? value} maxLength={maxLength} autoComplete="off" onChange={event => setEdit({ text: event.target.value })}
        onBlur={save} onKeyDown={event => { if (event.key === 'Enter' && !isComposing(event.nativeEvent)) save(); }} />}
    </SettingsRow>
  );
}

function Identity({ publicKey }: { publicKey: string }) {
  const [state, dispatch] = useReducer(replaceTransition, { kind: 'idle' });
  function confirm() {
    if (state.kind !== 'review' || state.key !== identityStore.getSnapshot().publicKeyBase64) return;
    const ticket = Symbol();
    dispatch({ kind: 'confirm', key: state.key, ticket });
    void identityStore.rotate().then(
      () => dispatch({ kind: 'done', ticket }),
      () => dispatch({ kind: 'failed', ticket }),
    );
  }
  return <>
    <SettingsGroup title="Identity" description="It lives in this browser only. If its site data is cleared, you get a new friend code, and only a recovery code brings your groups back.">
      <SettingsRow title="Replace your identity" description="Gives you a new friend code. You lose access to the groups and direct messages of this one.">
        <Button variant="danger" busy={state.kind === 'saving'} aria-label="Replace identity" onClick={() => dispatch({ kind: 'review', key: publicKey })}>Replace</Button>
      </SettingsRow>
    </SettingsGroup>
    {state.kind === 'done' && <Banner tone="info">Identity replaced. Share your new code from Friends.</Banner>}
    {state.kind === 'failed' && <Banner tone="error">Couldn’t replace your identity. Check that this browser may store data, and try again.</Banner>}
    {state.kind === 'review' && <ConfirmDialog danger title="Replace your identity on this device?" confirm="Replace identity"
      body="Your old code stops working. You lose access through this identity to groups and direct messages, including groups you own, so transfer ownership first. Your contacts stay on this device and will need your new code."
      onCancel={() => dispatch({ kind: 'cancel' })} onConfirm={confirm} />}
  </>;
}
