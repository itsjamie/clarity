import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useNavigate } from 'react-router-dom';

import { BestFor } from '@/components/room/best-for';
import { Avatar } from '@/components/ui/avatar';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Select } from '@/components/ui/field';
import { Segmented } from '@/components/ui/segmented';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { DEFAULT_APPROVAL_VIEWERS, MAXIMUM_VIEWERS, VIEWER_LIMITS } from '@/config/room';
import type { RoomAccessPolicy } from '@/generated/protocol';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore, identityStore } from '@/lib/presence/presence-service';
import { loadAppSettings } from '@/lib/settings/app-settings';
import {
  storePresenterCredentials,
  storeRoomCaptureMode,
} from '@/lib/storage/session-storage';
import type { CaptureMode } from '@/lib/webrtc/profiles';
import { createRoom } from '../api/create-room';
import { sharingProblem } from '../sharing-problem';
import {
  createRoomFormTransition,
  EDITING_CREATE_ROOM_FORM,
  type CreateRoomFormEvent,
  type CreateRoomFormState,
} from './create-room-form-machine';

const ACCESS: Record<RoomAccessPolicy, { label: string; detail: string }> = {
  public: { label: 'Anyone', detail: `Anyone with the link can join right away. Up to ${MAXIMUM_VIEWERS} viewers at once.` },
  approvalRequired: { label: 'Ask me first', detail: 'People wait until you let them in.' },
  friendsOnly: { label: 'Friends only', detail: 'Only the friends you pick can join.' },
};

/** How many a new room lets in. Whoever asks everyone at the door rather has few. */
const LIMITS: Record<RoomAccessPolicy, number> = {
  public: MAXIMUM_VIEWERS, approvalRequired: DEFAULT_APPROVAL_VIEWERS, friendsOnly: MAXIMUM_VIEWERS,
};

const HOURS = [1, 2, 4, 8];

function accessSummary(policy: RoomAccessPolicy, friends: number, selected: number): string {
  if (policy !== 'friendsOnly' || friends === 0) return ACCESS[policy].detail;
  if (selected === 0) return 'Choose at least one friend. Only selected friends can join.';
  return selected === 1 ? 'Only the selected friend can join.' : `Only the ${selected} selected friends can join.`;
}

/** A confirmation may wait. Only leave the current call after rechecking the selection. */
export type SubmitRoom = (beforeCreate?: () => void) => void;

interface CreateRoomFormProps {
  /** What to call a friend. Otherwise it is your own name for them, or their code. */
  nameOf?: (code: string) => string;
  /** Somebody sent the form. Calling `create` goes on, now or after a question. */
  onSubmit?: (create: SubmitRoom) => void;
  /** Runs once the app has moved to the new room, so a dialog hosting the form can close. */
  onCreated?: () => void;
  /** Lays out the fields and the button. Where no screen can be shared there is no button, and the
   * fields only say why. */
  children: (parts: { fields: ReactNode; create?: ReactNode }) => ReactNode;
}

/** Who can join a new room, what it is for and how long it stays open. */
export function CreateRoomForm({ nameOf, onSubmit = create => create(), onCreated, children }: CreateRoomFormProps) {
  const navigate = useNavigate();
  const id = useId();
  const problem = sharingProblem();
  const { status } = useSessionState(identityStore);
  // Only confirmed-mutual contacts can be allowlisted, matching the desktop
  // client: a code typed in but never confirmed is not yet a friend.
  const friends = useSessionState(contactsStore).contacts
    .filter((contact) => contact.confirmed)
    .map(({ code, name }) => ({ code, name: nameOf?.(code) ?? (name.trim() || code) }))
    .sort((a, b) => a.name.localeCompare(b.name));
  const [limits, setLimits] = useState(LIMITS);
  const [hours, setHours] = useState(2);
  const [accessPolicy, setAccessPolicy] = useState<RoomAccessPolicy>('public');
  const [captureMode, setCaptureMode] = useState<CaptureMode>(() => loadAppSettings().captureMode);
  const [picked, setPicked] = useState<readonly string[]>([]);
  const [form, setForm] = useState<CreateRoomFormState>(EDITING_CREATE_ROOM_FORM);
  const dispatch = (event: CreateRoomFormEvent) =>
    setForm((current) => createRoomFormTransition(current, event));
  const request = useRef<AbortController>(undefined);
  useEffect(() => () => request.current?.abort(), []);
  // A friend can be removed in another tab while this form is open. Only the names
  // still on the checklist count, both on screen and in the request.
  const selected = friends.filter(({ code }) => picked.includes(code)).map(({ code }) => code);
  const everyone = friends.length > 0 && selected.length === friends.length;
  const needsFriend = accessPolicy === 'friendsOnly' && selected.length === 0;
  const busy = form.kind !== 'editing';

  const toggle = (code: string) =>
    setPicked((codes) => codes.includes(code) ? codes.filter((existing) => existing !== code) : [...codes, code]);

  const create = async (beforeCreate?: () => void) => {
    if (accessPolicy === 'friendsOnly') {
      // A second tab can remove a friend while the question about leaving a call is open.
      const { contacts } = contactsStore.getSnapshot();
      const confirmed = new Set(contacts.filter(friend => friend.confirmed).map(friend => friend.code));
      if (selected.some(code => !confirmed.has(code))) {
        dispatch({ type: 'selectionChanged' });
        return;
      }
    }
    beforeCreate?.();
    const { signal } = (request.current = new AbortController());
    const expiresInSeconds = hours * 3_600;
    dispatch({ type: 'submit' });
    let presenterPath: string;
    try {
      const room = await createRoom({
        maximumViewers: limits[accessPolicy],
        expiresInSeconds,
        accessPolicy,
        ...(accessPolicy === 'friendsOnly' ? { allowedFriendCodes: selected } : {}),
      }, signal);
      if (signal.aborted) return;
      storePresenterCredentials(room.roomId, {
        presenterSecret: room.presenterSecret,
        viewerUrl: room.viewerUrl,
      }, expiresInSeconds);
      storeRoomCaptureMode(room.roomId, captureMode);
      presenterPath = room.presenterPath;
    } catch (caught) {
      if (signal.aborted) return;
      dispatch({
        type: 'failed',
        error: caught instanceof Error ? caught.message : 'The room could not be created.',
      });
      return;
    }
    dispatch({ type: 'created' });
    await navigate(presenterPath);
    onCreated?.();
  };

  if (problem) return children({ fields: <p className="quiet">{problem}</p> });

  // Friends belong to an identity, so a guest has none to pick.
  const policies: RoomAccessPolicy[] = ['public', 'approvalRequired', ...(status === 'ready' ? ['friendsOnly' as const] : [])];
  const fields = (
    <fieldset className="create-room" disabled={busy} aria-label="Room settings">
      <fieldset>
        <legend>Who can join</legend>
        <Segmented
          full
          label="Who can join"
          value={accessPolicy}
          options={policies.map((value) => ({ value, label: ACCESS[value].label }))}
          onChange={setAccessPolicy}
        />
        <p id={`${id}-access`} aria-live="polite">
          {accessSummary(accessPolicy, friends.length, selected.length)}
        </p>
      </fieldset>

      {accessPolicy === 'friendsOnly' && (friends.length === 0 ? (
        <Banner tone="warning">You have no friends here yet, so nobody could join. Choose another option, or add a friend first.</Banner>
      ) : (
        <div role="group" aria-labelledby={`${id}-friends`}>
          <div className="create-room__head">
            <h3 id={`${id}-friends`}>Which friends</h3>
            {friends.length > 1 && (
              <Button size="sm" variant="ghost" onClick={() => setPicked(everyone ? [] : friends.map(({ code }) => code))}>
                {everyone ? 'Select none' : 'Select all'}
              </Button>
            )}
          </div>
          <div className="create-room__friends">
            {friends.map(({ code, name }) => (
              <label key={code}>
                <input type="checkbox" checked={picked.includes(code)} onChange={() => toggle(code)} />
                <Avatar name={name} size={24} />
                <span>{name}</span>
              </label>
            ))}
          </div>
        </div>
      ))}

      <SettingsGroup>
        <BestFor value={captureMode} onChange={setCaptureMode} />
        <SettingsRow title="Closes after">
          {(control) => (
            <Select {...control} value={hours} onChange={(event) => setHours(Number(event.target.value))}>
              {HOURS.map((count) => <option key={count} value={count}>{count === 1 ? '1 hour' : `${count} hours`}</option>)}
            </Select>
          )}
        </SettingsRow>
        {accessPolicy !== 'public' && (
          <SettingsRow title="Viewer limit">
            {(control) => (
              <Select {...control} value={limits[accessPolicy]} onChange={(event) => setLimits({ ...limits, [accessPolicy]: Number(event.target.value) })}>
                {VIEWER_LIMITS.map((count) => <option key={count}>{count}</option>)}
              </Select>
            )}
          </SettingsRow>
        )}
      </SettingsGroup>

      {form.kind === 'editing' && form.error && <Banner tone="error">{form.error}</Banner>}
    </fieldset>
  );
  return (
    <form onSubmit={(event) => {
      event.preventDefault();
      if (!busy && !needsFriend) onSubmit(beforeCreate => void create(beforeCreate));
    }}>
      {children({
        fields,
        create: (
          <Button
            type="submit"
            variant="primary"
            size="lg"
            aria-describedby={`${id}-access`}
            busy={busy}
            disabled={needsFriend}
          >
            Create room
          </Button>
        ),
      })}
    </form>
  );
}
