import { useCallback, useEffect, useMemo, useReducer, useRef } from 'react';
import { useSessionState } from '@/hooks/use-session-state';
import { deviceListTransition } from './device-list-machine';
import { choosesOutput } from './devices';
import type { VoiceSnapshot } from './voice-engine';
import type { VoicePreferences } from './voice-preferences';

/** The choices for calls while there is none: the same shape as a call has, so
 * that one component shows both. `access` is what the browser wants first. */
export function useVoiceSetup(preferences: VoicePreferences) {
  const choices = useSessionState(preferences);
  const [devices, dispatch] = useReducer(deviceListTransition, { kind: 'unknown' });
  const latest = useRef<symbol>(undefined);

  const look = useCallback(async () => {
    const ticket = latest.current = Symbol();
    const found = await navigator.mediaDevices.enumerateDevices();
    return ticket === latest.current ? found : undefined;
  }, []);

  /** Again after the microphone was allowed elsewhere on the page. */
  const refresh = useCallback(() => {
    if (navigator.mediaDevices) void look().then(found => { if (found) dispatch({ kind: 'list', devices: found }); }, () => undefined);
  }, [look]);

  useEffect(() => {
    refresh();
    const { mediaDevices } = navigator;
    mediaDevices?.addEventListener?.('devicechange', refresh);
    return () => {
      latest.current = undefined;
      mediaDevices?.removeEventListener?.('devicechange', refresh);
    };
  }, [refresh]);

  /** Lets go of the microphone at once. Only the permission matters. */
  const ask = useCallback(async () => {
    const ticket = Symbol();
    dispatch({ kind: 'ask', ticket });
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      stream.getTracks().forEach(track => track.stop());
      const found = await look();
      if (found) dispatch({ kind: 'allowed', ticket, devices: found });
    } catch {
      dispatch({ kind: 'refused', ticket });
    }
  }, [look]);

  const engine = useMemo(() => ({
    selectInput: (input: string) => preferences.choose({ input }),
    selectOutput: (output: string) => preferences.choose({ output }),
    setProcessing: (processing: VoiceSnapshot['processing']) => preferences.choose({ processing }),
    pushToTalk: (pushToTalk: boolean) => preferences.choose({ pushToTalk }),
  }), [preferences]);
  const listed = devices.kind === 'listed' ? devices : { inputs: [], outputs: [] };
  return {
    engine, refresh,
    snapshot: { ...choices, inputs: listed.inputs, outputs: listed.outputs, supportsOutput: choosesOutput() },
    access: { state: devices.kind, ask: () => void ask() },
  };
}
