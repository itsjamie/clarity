/**
 * Join starts a fresh joining attempt. Only its own connected or failed
 * response can complete it. Disconnect is terminal until another explicit
 * join. Leave always returns to idle. Each new attempt and mic request owns
 * a unique object, so delayed results cannot revive cancelled capture.
 *
 * Connected starts muted or deafened, preserving the chosen talk mode.
 * A previous press or permission request can never start capture on rejoin.
 * Unmute or a held PTT key requests the microphone.
 * Grant opens it, failure, cancellation and device changes close it. Key up
 * closes PTT only. Hiding cancels pending requests and held PTT,
 * preserving an already open manual microphone. Changing mode, deafening and undeafening always close
 * capture. Only open can transmit, and deafened cannot request capture.
 * Unavailable is muted with the reason to show: the selected input is
 * missing, capture was denied or failed, or the open input ended. A new
 * request, another input or a returned device clears it. The selected input
 * being present clears only missing. Deafening drops it.
 * A fresh grant may replace the stopped input on the same publication.
 * Only the current open state may unmute after a delayed replacement.
 */
type Mode = 'manual' | 'ptt';
type Unavailable = 'missing' | 'denied' | 'ended';
type Mic =
  | { kind: 'deafened'; mode: Mode }
  | { kind: 'muted'; mode: Mode }
  | { kind: 'unavailable'; mode: Mode; reason: Unavailable }
  | { kind: 'requesting'; mode: Mode }
  | { kind: 'open'; mode: Mode };

export type VoiceState =
  | { kind: 'idle' }
  | { kind: 'joining'; session: symbol }
  | { kind: 'failed' }
  | { kind: 'connected'; session: symbol; mic: Mic };

export type RestingMic = Extract<Mic, { kind: 'deafened' | 'muted' }>;

export type VoiceEvent =
  | { kind: 'join'; session: symbol }
  | { kind: 'connected'; session: symbol; initial?: RestingMic }
  | { kind: 'failed'; session: symbol }
  | { kind: 'leave' | 'hidden' | 'mute' | 'unmute' | 'down' | 'up' | 'deafen' | 'undeafen' }
  | { kind: 'input' | 'missing' | 'present' | 'returned' }
  | { kind: 'mode'; mode: Mode }
  | { kind: 'granted'; mic: Mic }
  | { kind: 'lost'; mic: Mic; reason: 'denied' | 'ended' };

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
  const { mic } = state;
  const { mode } = mic;
  const muted = (): VoiceState => ({ ...state, mic: { kind: 'muted', mode } });
  const unavailable = (reason: Unavailable): VoiceState => ({ ...state, mic: { kind: 'unavailable', mode, reason } });
  if (event.kind === 'mode') {
    if (event.mode === mode) return state;
    const resting: Mic = mic.kind === 'deafened' || mic.kind === 'unavailable' ? mic : { kind: 'muted', mode };
    return { ...state, mic: { ...resting, mode: event.mode } };
  }
  if (mic.kind === 'deafened') return event.kind === 'undeafen' ? muted() : state;
  switch (event.kind) {
    case 'deafen': return { ...state, mic: { kind: 'deafened', mode } };
    case 'lost': return mic === event.mic ? unavailable(event.reason) : state;
    case 'missing': return mic.kind === 'unavailable' && mic.reason === 'missing' ? state : unavailable('missing');
    case 'present': return mic.kind === 'unavailable' && mic.reason === 'missing' ? muted() : state;
    case 'returned': return mic.kind === 'unavailable' ? muted() : state;
    case 'input': return muted();
    case 'granted': return mic.kind === 'requesting' && mic === event.mic
      ? { ...state, mic: { kind: 'open', mode } } : state;
    case 'hidden': return mic.kind === 'requesting' || (mode === 'ptt' && mic.kind === 'open') ? muted() : state;
    case 'mute': return mic.kind === 'unavailable' ? state : muted();
    case 'up': return mode === 'ptt' && mic.kind !== 'unavailable' ? muted() : state;
    case 'down':
    case 'unmute':
      return (mic.kind === 'muted' || mic.kind === 'unavailable') && (event.kind === 'down') === (mode === 'ptt')
        ? { ...state, mic: { kind: 'requesting', mode } } : state;
    default: return state;
  }
}
