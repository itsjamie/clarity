import { useRef, useState } from 'react';

import { useKeptFocus } from '@/components/room/use-kept-focus';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import type { PeerSnapshot } from '@/generated/protocol';

import { viewerName } from './viewer-name';

/** More people than this share one line until someone asks who they are. */
const ROWS = 3;

interface JoinRequestsProps {
  people: readonly PeerSnapshot[];
  /** No place is left, so nobody else can be let in. */
  full: boolean;
  /** The server hears the answers. */
  connected: boolean;
  /** People an answer is on its way for. */
  answered: ReadonlySet<string>;
  onLetIn: (peerId: string) => void;
  onDecline: (peerId: string) => void;
  onChangeLimit: () => void;
}

/** Who asks to come in, above the stage and never over it. */
export function JoinRequests({
  people, full, connected, answered, onLetIn, onDecline, onChangeLimit,
}: JoinRequestsProps) {
  const [listed, setListed] = useState(false);
  const region = useRef<HTMLElement>(null);
  // After an answer the keyboard goes on with the next person.
  useKeptFocus(region, () => region.current?.querySelector('[data-let-in]') ?? null);
  const many = people.length > ROWS;
  return (
    <section ref={region} aria-label="Join requests" className="join-requests">
      {/* Told once for everyone who waits, not once for each button. */}
      <p role="status" className="sr-only">
        {people.length === 1 ? `${viewerName(people[0]!)} wants to join.` : `${people.length} people want to join.`}
      </p>
      {many && (
        <div className="join-requests__sum">
          <strong>{people.length} people want to join</strong>
          <Button size="sm" variant="ghost" aria-expanded={listed} onClick={() => setListed(!listed)}>
            {listed ? 'Hide list' : 'Show list'}
          </Button>
        </div>
      )}
      {(listed || !many) && (
        <ul>
          {people.map((person) => {
            const name = viewerName(person);
            const busy = answered.has(person.peerId);
            // Two people can choose the same name. Identify each at the point of decision.
            const identity = person.friendCode ? `Friend code ${person.friendCode}` : 'Unverified. Anyone with the link can ask, under any name.';
            return (
              <li key={person.peerId}>
                <Avatar name={name} size={32} />
                <p>
                  <strong title={name}>{name}</strong>
                  <span>{person.friendCode ? `wants to join · ${person.friendCode}` : 'wants to join · Unverified'}</span>
                </p>
                <Button
                  variant="ghost"
                  disabled={!connected || busy}
                  aria-label={`Decline ${name}`}
                  aria-description={identity}
                  onClick={() => onDecline(person.peerId)}
                >
                  Decline
                </Button>
                <Button
                  data-let-in
                  variant="primary"
                  busy={busy}
                  disabled={!connected || full}
                  aria-label={`Let in ${name}`}
                  aria-description={identity}
                  onClick={() => onLetIn(person.peerId)}
                >
                  Let in
                </Button>
              </li>
            );
          })}
        </ul>
      )}
      {full && (
        <div className="join-requests__full">
          <p>The room is full. Raise the viewer limit to let more people in.</p>
          <Button size="sm" onClick={onChangeLimit}>Change limit</Button>
        </div>
      )}
    </section>
  );
}
