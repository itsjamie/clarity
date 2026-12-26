import { useRef, useState, type FormEvent, type RefObject } from 'react';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Field, TextInput } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { useNames } from '@/features/groups/session/groups-context';
import { useSessionState } from '@/hooks/use-session-state';
import { INVITE_TTL_MS } from '@/lib/identity/contacts-store';
import { contactsStore, identityStore } from '@/lib/presence/presence-service';
import { FriendCode } from './friend-code';

/** Both halves of becoming friends: their code goes in, and yours goes out. */
export function AddFriend({ code: pasted = '', nickname }: { code?: string; nickname?: RefObject<HTMLInputElement | null> }) {
  const { friendCode } = useSessionState(identityStore);
  const { contacts } = useSessionState(contactsStore);
  const { nameOf } = useNames();
  const [code, setCode] = useState(pasted);
  const [name, setName] = useState('');
  const [error, setError] = useState<string>();
  const [asked, setAsked] = useState<string>();
  const request = contacts.find(contact => contact.code === asked && !contact.confirmed);
  const field = useRef<HTMLInputElement>(null);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!code.trim()) return;
    field.current?.focus();
    try {
      setAsked(contactsStore.add(code, name, friendCode).code);
      setCode('');
      setName('');
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : 'The friend could not be added.');
    }
  };
  return (
    <div className="add-friend">
      <form className="add-friend__form" aria-label="Add a friend" onSubmit={submit}>
        <Field label="Friend code" error={error}>
          {control => <TextInput {...control} ref={field} mono value={code} placeholder="clr-ABCD-EFGH" autoComplete="off" autoCapitalize="none" autoCorrect="off" spellCheck={false}
            onChange={event => {
              setCode(event.target.value);
              setError(undefined);
              setAsked(undefined);
            }} />}
        </Field>
        <Field label="Nickname">
          {control => <TextInput {...control} ref={nickname} value={name} placeholder="Optional, only for you" autoComplete="off" onChange={event => setName(event.target.value)} />}
        </Field>
        <Button type="submit" size="lg" variant="primary" disabled={!code.trim()}>Send request</Button>
      </form>
      <p role="status" className="add-friend__sent" data-waits={request?.unsent}>
        {request && (request.unsent ? <>Your request to {nameOf(request.code)} goes out once you’re connected.</>
          : <><Icon name="check" size={16} />Request sent to {nameOf(request.code)}. It waits {INVITE_TTL_MS / 60_000} minutes for an answer.</>)}
      </p>
      <div className="add-friend__yours">
        <div>
          <h3>Your friend code</h3>
          <p>Send it to whoever should add you.</p>
        </div>
        <FriendCode />
      </div>
    </div>
  );
}

/** The same from anywhere. A code from the search is filled in already. */
export function AddFriendDialog({ code, onClose }: { code?: string; onClose: () => void }) {
  const nickname = useRef<HTMLInputElement>(null);
  return (
    <Dialog title="Add a friend" subtitle="Add each other to see who is online and join each other’s rooms." width={600}
      initialFocus={code ? nickname : undefined} onClose={onClose}>
      <AddFriend code={code} nickname={nickname} />
    </Dialog>
  );
}
