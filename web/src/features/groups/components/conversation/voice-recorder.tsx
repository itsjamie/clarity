import { useCallback, useEffect, useId, useImperativeHandle, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type RefObject } from 'react';
import { isTyping } from '@/components/room/typing';
import { IconButton } from '@/components/ui/button';
import { MessageBox } from '@/components/ui/message-box';
import { ignoreSecondPress } from '@/components/ui/second-press';
import type { GroupSnapshot } from '@/generated/protocol';
import { useLasting } from '@/hooks/use-lasting';
import { PIECE } from '@/lib/media/bars';
import { replyTarget, resolveReply, type ChannelState, type Conversation } from '../../session/channel-machine';
import { draftOf, type Draft } from '../../session/drafts-machine';
import type { MediaFacts } from '../../session/file-machine';
import { useCallMedia, useGroupsSession } from '../../session/groups-context';
import { playTime } from '../../session/media-words';
import { Audience, ReplyRow } from './composer-parts';
import { canSend } from './recording-machine';
import { usePlayer } from './use-player';
import { VoiceBars } from './voice-bars';
import { VoiceControls } from './voice-controls';
import { VoiceRecording } from './voice-recording';

/** The voice message of a draft, from its first sound until someone sends it. */
export type Voice = { kind: 'recording'; nonce: string } | { kind: 'chosen'; nonce: string; file: File; media: MediaFacts };

/** How many bars follow the voice, for a wide screen. */
const ROOM = 300;
/** A control that someone reached with the keyboard. It takes Enter for itself. */
const REACHED = ':is(a, button, input, summary):focus-visible';

interface VoiceRecorderProps {
  group: GroupSnapshot;
  at: Conversation;
  chat: ChannelState;
  draft: Draft;
  voice: Voice;
  /** What has the focus while someone records here. */
  writer: RefObject<HTMLElement | null>;
  /** A recording that waits here does not take the focus. */
  quiet: boolean;
}

/** The message box while it has a voice message: its recorder, and then the
 * recording to listen to. Give it the key of its nonce. */
export function VoiceRecorder({ group, at, chat, draft, voice, writer, quiet }: VoiceRecorderProps) {
  const session = useGroupsSession();
  const { nonce } = voice;
  const form = useRef<HTMLFormElement>(null);
  const row = useRef<HTMLDivElement>(null);
  /** The last click or key here, which may be the one that sent it. */
  const pressed = useRef<Parameters<typeof ignoreSecondPress>[0]>({ detail: 0 });
  const [recording] = useState(() => new VoiceRecording({
    nonce, microphone: session.media.preferences, playing: session.playing, most: group.media?.size ?? 0,
    done: (result, send) => {
      const { file } = draftOf(session.getDrafts(), at);
      // Someone canceled it meanwhile.
      if (file.kind !== 'recording' || file.nonce !== nonce) return;
      session.draft(at, { kind: 'file', event: result });
      if (!send) return;
      session.upload(at, send.replyTo);
      // Only now the text comes back, and its own Send stands in the same place.
      ignoreSecondPress(pressed.current);
    },
  }));
  const state = useSyncExternalStore(recording.subscribe, recording.getSnapshot);
  const records = voice.kind === 'recording';
  // The microphone closes in the same moment in which the red dot goes.
  useLayoutEffect(() => records ? recording.show(row.current!) : undefined, [recording, records]);

  const reply = resolveReply(draft.reply, chat);
  const replyId = useId();
  // What it answers may be gone. It goes out all the same, because after a Send
  // that does nothing the microphone would still be open.
  const replyTo = reply.kind === 'replying' ? replyTarget(reply) : undefined;
  const send = () => {
    if (records) recording.send(replyTo);
    else session.upload(at, replyTo);
  };
  const cancel = useCallback(() => session.draft(at, { kind: 'file', event: { kind: 'cancel' } }), [at, session]);

  useImperativeHandle(writer, () => row.current!, []);
  // Whoever starts a recording goes on here.
  const [taking] = useState(records || !quiet);
  useEffect(() => { if (taking) row.current!.focus({ preventScroll: true }); }, [taking]);
  useEffect(() => {
    // The key itself would make a control that was only clicked look the same.
    let reached: Element | null = null;
    const look = (focus: Element | null) => { reached = focus?.matches(REACHED) ? focus : null; };
    look(document.activeElement);
    const focus = (event: FocusEvent) => look(event.target as Element);
    const press = (event: KeyboardEvent) => {
      const { key, target } = event;
      // Ctrl and Esc open the Start menu, and the page hears of it too.
      if (event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
      if (event.repeat || event.defaultPrevented || isTyping(target) || document.querySelector('dialog[open]')) return;
      if (key !== 'Escape' && (key !== 'Enter' || target === reached)) return;
      // The text box comes back with the focus, and would take the key too.
      event.preventDefault();
      if (key === 'Escape') return cancel();
      ignoreSecondPress(pressed.current = { detail: 0 });
      form.current!.requestSubmit();
    };
    window.addEventListener('focusin', focus);
    window.addEventListener('keydown', press);
    return () => {
      window.removeEventListener('focusin', focus);
      window.removeEventListener('keydown', press);
    };
  }, [cancel]);

  const { player } = session;
  const played = usePlayer(nonce);
  useEffect(() => () => player.drop(nonce), [nonce, player]);
  const waiting = useLasting(state.kind === 'opening' && records, 500);
  const words = !records ? 'Recording stopped.' : 'levels' in state ? 'Recording.' : waiting ? 'Waiting for the microphone…' : '';
  return <form ref={form} className="composer" onClick={event => {
    // A second one could send the text that comes back.
    if ((event.target as Element).closest('button')) ignoreSecondPress(pressed.current = event);
  }} onSubmit={event => {
    event.preventDefault();
    send();
  }}>
    <MessageBox ready={!records || canSend(state) || 'soon'} above={<div className="composer__extras">
      <ReplyRow id={replyId} group={group} reply={reply} voice
        onCancel={() => session.draft(at, { kind: 'reply', choice: { kind: 'plain' } })} />
    </div>}>
      <div ref={row} className="recorder" role="group" aria-label="Voice message" aria-describedby={reply.kind === 'plain' ? undefined : replyId}
        tabIndex={-1} data-recording={records || undefined}>
        <IconButton icon="close" label="Cancel" onClick={cancel} />
        {!records ? <VoiceControls clip={{ id: nonce, milliseconds: voice.media.milliseconds, from: voice.file }} waveform={voice.media.waveform} />
          : 'levels' in state ? <>
            <span className="recorder__time ui-recording" role="timer">{playTime(state.levels.length * PIECE / 1_000)}</span>
            <span className="recorder__bars" style={{ '--bars': ROOM } as CSSProperties}><VoiceBars levels={state.levels.slice(-ROOM)} room={ROOM} /></span>
            <IconButton icon="stop" label="Stop" variant="neutral" onClick={() => {
              recording.stop();
              // The pressed button goes away.
              row.current!.focus({ preventScroll: true });
            }} />
          </> : <span className="recorder__wait">{words}</span>}
      </div>
    </MessageBox>
    <p className="composer__note">
      {played.kind === 'failed' && <span className="composer__problem" role="alert">{played.error} </span>}
      {!records && voice.media.note && <span className="recorder__note">{voice.media.note} </span>}
      <MutedInCall />
      <Audience group={group} file />
    </p>
    <p className="sr-only" role="status">{words}</p>
  </form>;
}

/** Starting a recording mutes the call, and it stays so afterwards. */
function MutedInCall() {
  const call = useCallMedia()?.snapshot;
  return call?.kind === 'connected' && call.muted && <span className="recorder__note">You’re muted in the call. </span>;
}
