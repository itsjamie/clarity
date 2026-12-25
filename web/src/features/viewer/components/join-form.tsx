import { useId, useState, type FormEvent } from 'react';

import { Button } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { touchFirst } from '@/hooks/use-media';
import { CHAT_MAX_SENDER_CHARACTERS } from '@/lib/chat/chat-channel';
import { GUEST_NAME } from '@/lib/chat/chat-log';

interface JoinFormProps {
  /** Whose room it is, when this browser knows. */
  host: string | null;
  suggestion: string;
  onJoin: (name: string) => void;
}

/** The first thing a guest sees: what this is, and one field between them and the screen. */
export function JoinForm({ host, suggestion, onJoin }: JoinFormProps) {
  const [name, setName] = useState(suggestion);
  const privacy = useId();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onJoin(name);
  };
  return (
    <form className="join-form" onSubmit={submit}>
      <Icon name="share-screen" size={36} />
      <h2>{host ? `Join ${host}’s room` : 'Join this room'}</h2>
      <p>Watch a shared screen in your browser. Nothing to install.</p>
      <Field label="Your name" hint="Optional. Everyone here can see it.">
        {(control) => (
          <TextInput
            {...control}
            // On a touch screen the keyboard would cover the button.
            autoFocus={!touchFirst()}
            autoComplete="name"
            placeholder={GUEST_NAME}
            maxLength={CHAT_MAX_SENDER_CHARACTERS}
            value={name}
            onChange={(event) => setName(event.currentTarget.value)}
          />
        )}
      </Field>
      <Button type="submit" variant="primary" size="lg" full aria-describedby={privacy}>Join room</Button>
      <p id={privacy} className="room-note">The presenter can see your network address while you are connected.</p>
    </form>
  );
}
