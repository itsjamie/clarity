/** A call claims one control channel per grant. New servers advertise the
 * peer protocol under its own name, alongside the previous screen socket.
 * A server without a peer ticket requires a forwarding choice before joining.
 * The selected grant lives only until this join completes or is abandoned. */
export type VoiceGrant =
  | { kind: 'peers'; ticket: string }
  | { kind: 'screens'; ticket: string }
  | { kind: 'legacy' };

export function voiceGrant({ peerTicket, screenTicket }: { peerTicket?: string; screenTicket?: string }): VoiceGrant {
  if (peerTicket) return { kind: 'peers', ticket: peerTicket };
  if (screenTicket) return { kind: 'screens', ticket: screenTicket };
  return { kind: 'legacy' };
}

/**
 * Join starts a fresh joining attempt. Only its own connected or failed
 * response can complete it. Disconnect is terminal until another explicit
 * join. Leave always returns to idle. Each new attempt and mic request owns
 * a unique object, so delayed results cannot revive cancelled capture.
 *
 * Connected starts muted, reconnected or deafened, preserving the chosen talk
 * mode. A previous press, permission request or open microphone can never
 * start capture on rejoin. Reconnected is muted, and says that the lost
 * connection cut off a microphone that was open. It lasts until the user
 * unmutes, mutes, deafens or changes the mode.
 *
 * Unmute or a held PTT key requests the microphone, and its grant opens it.
 * An open microphone was opened by this person. Another input or other
 * processing therefore does not close it: replacing stops the old capture and
 * asks for the new one, whose grant opens it again. A request that is still
 * out starts over. Whatever is muted stays muted. Only a microphone that
 * fails or is gone closes by itself, as unavailable with the reason to show:
 * the selected input is missing, the browser blocked capture, it failed, or the
 * open input ended. A new request, mute, another input or a returned device
 * clears it. The selected input being present clears only missing. Deafening
 * drops it.
 *
 * Key up closes PTT only. Hiding cancels pending requests and held PTT,
 * preserving a manual microphone that is open or being replaced. Changing
 * mode, deafening and undeafening always close capture. Only open can
 * transmit, and deafened cannot request capture.
 *
 * Testing lends the microphone to a test that nobody in the call hears, from
 * any state. It remembers what to put back: deafened, muted, or a manual
 * microphone that was open, which then opens like one that was replaced.
 * Mute, deafen, undeafen and another mode change what comes back. Keys, unmute
 * and news about devices wait until the test is over.
 *
 * A fresh grant may replace the stopped input on the same publication.
 * Only the current open state may unmute after a delayed replacement.
 */
type Mode = 'manual' | 'ptt';
type Unavailable = 'missing' | 'blocked' | 'failed' | 'ended';
export type Mic =
  | { kind: 'deafened'; mode: Mode }
  | { kind: 'muted'; mode: Mode }
  | { kind: 'reconnected'; mode: 'manual' }
  | { kind: 'unavailable'; mode: Mode; reason: Unavailable }
  | { kind: 'requesting'; mode: Mode }
  | { kind: 'open'; mode: Mode }
  | { kind: 'replacing'; mode: Mode }
  | { kind: 'testing'; mode: Mode; then: 'deafened' | 'muted' | 'open' };

export type VoiceState =
  | { kind: 'idle' }
  | { kind: 'joining'; session: symbol }
  | { kind: 'failed' }
  | { kind: 'connected'; session: symbol; mic: Mic };

export type RestingMic = Extract<Mic, { kind: 'deafened' | 'muted' | 'reconnected' }>;

type MicEvent =
  | { kind: 'hidden' | 'mute' | 'unmute' | 'down' | 'up' | 'deafen' | 'undeafen' | 'test' | 'tested' }
  | { kind: 'input' | 'processing' | 'missing' | 'present' | 'returned' }
  | { kind: 'mode'; mode: Mode }
  | { kind: 'granted'; mic: Mic }
  | { kind: 'lost'; mic: Mic; reason: Exclude<Unavailable, 'missing'> };

export type VoiceEvent =
  | { kind: 'join'; session: symbol }
  | { kind: 'connected'; session: symbol; initial?: RestingMic }
  | { kind: 'failed'; session: symbol }
  | { kind: 'leave' }
  | MicEvent;

export function transition(state: VoiceState, event: VoiceEvent): VoiceState {
  if (event.kind === 'join') return { kind: 'joining', session: event.session };
  if (event.kind === 'leave') return { kind: 'idle' };
  if (state.kind === 'idle' || state.kind === 'failed') return state;
  if ('session' in event && event.session !== state.session) return state;
  if (event.kind === 'failed') return { kind: 'failed' };
  if (state.kind === 'joining') {
    return event.kind === 'connected'
      ? { ...state, kind: 'connected', mic: event.initial ?? { kind: 'muted', mode: 'manual' } }
      : state;
  }
  if (event.kind === 'connected') return state;
  const mic = step(state.mic, event);
  return mic === state.mic ? state : { ...state, mic };
}

/** The others hear this person, apart from the moment in which one microphone replaces another. */
export function heard(mic: Mic): boolean {
  return mic.kind === 'open' || mic.kind === 'replacing';
}

/** What the next session starts with. Nothing that was open or asked for goes on by itself. */
export function resting(mic: Mic): RestingMic {
  const { mode } = mic;
  const before = mic.kind === 'testing' ? mic.then : mic.kind;
  if (before === 'deafened') return { kind: 'deafened', mode };
  return mode === 'manual' && (before === 'reconnected' || before === 'open' || before === 'replacing')
    ? { kind: 'reconnected', mode } : { kind: 'muted', mode };
}

function step(mic: Mic, event: MicEvent): Mic {
  const { mode } = mic;
  const to = (kind: 'deafened' | 'muted' | 'requesting' | 'open' | 'replacing'): Mic => ({ kind, mode });
  if (event.kind === 'mode') return event.mode === mode ? mic : switched(mic, event.mode);
  if (mic.kind === 'testing') return duringTest(mic, event);
  if (event.kind === 'test') {
    const then = mic.kind === 'deafened' ? 'deafened' : mode === 'manual' && heard(mic) ? 'open' : 'muted';
    return { kind: 'testing', mode, then };
  }
  if (mic.kind === 'deafened') return event.kind === 'undeafen' ? to('muted') : mic;
  const closed = mic.kind === 'muted' || mic.kind === 'reconnected' || mic.kind === 'unavailable';
  switch (event.kind) {
    case 'deafen': return to('deafened');
    case 'down':
    case 'unmute': return closed && (event.kind === 'down') === (mode === 'ptt') ? to('requesting') : mic;
    case 'mute': return mic.kind === 'muted' ? mic : to('muted');
    case 'up': return mode === 'ptt' && !closed ? to('muted') : mic;
    case 'hidden': return mic.kind === 'requesting' || (mode === 'ptt' && !closed) ? to('muted') : mic;
    case 'granted': return mic === event.mic && !closed ? to('open') : mic;
    case 'lost': return mic === event.mic ? { kind: 'unavailable', mode, reason: event.reason } : mic;
    case 'missing': return missing(mic) ? mic : { kind: 'unavailable', mode, reason: 'missing' };
    case 'present': return missing(mic) ? to('muted') : mic;
    case 'returned': return mic.kind === 'unavailable' ? to('muted') : mic;
    case 'input':
    case 'processing':
      if (mic.kind === 'requesting') return to('requesting');
      if (heard(mic)) return to('replacing');
      return mic.kind === 'unavailable' && event.kind === 'input' ? to('muted') : mic;
    default: return mic;
  }
}

const missing = (mic: Mic) => mic.kind === 'unavailable' && mic.reason === 'missing';

function switched(mic: Mic, mode: Mode): Mic {
  if (mic.kind === 'testing') return { ...mic, mode, then: mic.then === 'deafened' ? 'deafened' : 'muted' };
  return mic.kind === 'deafened' || mic.kind === 'unavailable' ? { ...mic, mode } : { kind: 'muted', mode };
}

function duringTest(mic: Extract<Mic, { kind: 'testing' }>, event: MicEvent): Mic {
  const { mode, then } = mic;
  const after = (next: typeof then): Mic => next === then ? mic : { ...mic, then: next };
  switch (event.kind) {
    case 'tested': return { kind: then === 'open' ? 'replacing' : then, mode };
    case 'mute': return then === 'open' ? after('muted') : mic;
    case 'deafen': return after('deafened');
    case 'undeafen': return then === 'deafened' ? after('muted') : mic;
    default: return mic;
  }
}
