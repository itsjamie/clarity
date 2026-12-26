import { useEffect, useReducer, useRef, type Ref } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Select } from '@/components/ui/field';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { Switch } from '@/components/ui/switch';
import type { DeviceList } from '../device-list-machine';
import type { Device } from '../devices';
import { measureMicrophone } from '../mic-test';
import { micTestTransition } from '../mic-test-machine';
import { soundTestTransition } from '../sound-test-machine';
import { playTestSound } from '../test-sound';
import type { VoiceEngine, VoiceSnapshot } from '../voice-engine';
import { LevelMeter } from './level-meter';

const processingChoices = [
  { key: 'noiseSuppression', label: 'Noise suppression', description: 'Less fan and keyboard noise.' },
  { key: 'autoGainControl', label: 'Automatic volume', description: 'Keeps your voice at an even level.' },
  { key: 'echoCancellation', label: 'Echo cancellation', description: 'Keeps others from hearing themselves through your speakers.' },
] as const;

interface VoiceChoicesProps {
  /** Carries out a choice: the engine of the call, or `useVoiceSetup` without one.
   * A call lends its microphone to the test and takes it back afterwards. */
  engine: Pick<VoiceEngine, 'selectInput' | 'selectOutput' | 'setProcessing' | 'pushToTalk'> & Partial<Pick<VoiceEngine, 'test'>>;
  snapshot: Pick<VoiceSnapshot, 'input' | 'inputs' | 'output' | 'outputs' | 'supportsOutput' | 'processing' | 'pushToTalk'>;
  /** What the browser wants before it names the devices. */
  access?: { state: DeviceList['kind']; ask: () => void };
  /** The browser let the microphone test in, so it now names the devices. */
  onAllowed?: () => void;
}

/** The microphone, the speakers, a test of each, and what happens to the voice.
 * Settings and the call show these same rows. */
export function VoiceChoices({ engine, snapshot, access, onAllowed }: VoiceChoicesProps) {
  const { input, inputs, output, outputs, supportsOutput, processing, pushToTalk } = snapshot;
  const supported = navigator.mediaDevices?.getSupportedConstraints?.();
  const [test, testMicrophone] = useReducer(micTestTransition, { kind: 'idle' });
  const [sound, testSpeakers] = useReducer(soundTestTransition, { kind: 'idle' });
  const microphone = useRef<HTMLSelectElement>(null);
  const constraints = (change: { input?: string; processing?: typeof processing } = {}) => {
    const id = change.input ?? input;
    return { ticket: Symbol(), constraints: { deviceId: id ? { exact: id } : undefined, channelCount: 1, ...change.processing ?? processing } };
  };

  const running = 'ticket' in test ? test : undefined;
  const testing = !!running;
  useEffect(() => {
    if (!testing) return;
    engine.test?.(true);
    return () => engine.test?.(false);
  }, [engine, testing]);
  useEffect(() => {
    if (running) return measureMicrophone(running.ticket, running.constraints, testMicrophone);
    // Every level is a new state of the same test.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [running?.ticket]);
  const measuring = test.kind === 'measuring';
  useEffect(() => { if (measuring) onAllowed?.(); }, [measuring, onAllowed]);

  const played = sound.kind === 'playing' ? sound : undefined;
  useEffect(() => played && playTestSound(played.ticket, played.output, testSpeakers), [played]);

  // The button that asked is gone with its question.
  const asked = useRef(false);
  useEffect(() => {
    if (access?.state === 'asking') asked.current = true;
    else if (asked.current && access?.state === 'listed') {
      asked.current = false;
      microphone.current?.focus();
    }
  }, [access?.state]);

  return <>
    <SettingsGroup title="Devices">
      {access && (access.state === 'concealed' || access.state === 'asking' || access.state === 'refused') &&
        <SettingsRow title="Find your devices" description={<span role="status">{access.state === 'refused'
          ? 'Your browser blocks the microphone. Allow it for this site, then try again.'
          : 'Your browser lists them once this site may use the microphone.'}</span>}>
          <Button busy={access.state === 'asking'} onClick={access.ask}>{access.state === 'refused' ? 'Try again' : 'Allow microphone'}</Button>
        </SettingsRow>}
      <DeviceRow ref={microphone} title="Microphone" value={input} devices={inputs} onChange={id => {
        engine.selectInput(id);
        testMicrophone({ kind: 'change', ...constraints({ input: id }) });
      }} />
      <SettingsRow title="Test your microphone" description={<>
        {!running && 'Shows how loud you are, for 10 seconds.'}
        <span role="status">{running && (measuring ? 'Say something. Nobody else hears it.' : 'Waiting for your browser’s permission…')}</span>
      </>}
        below={<>
          <LevelMeter level={measuring ? test.level : 0} />
          {test.kind === 'failed' && <Banner tone="error">The test didn’t work. Check the microphone, and that your browser may use it.</Banner>}
        </>}>
        {running ? <Button aria-label="Stop test" onClick={() => testMicrophone({ kind: 'stop', ticket: running.ticket })}>Stop</Button>
          : <Button aria-label="Test microphone" onClick={() => testMicrophone({ kind: 'start', ...constraints() })}>Test</Button>}
      </SettingsRow>
      {supportsOutput ? <DeviceRow title="Speakers" value={output} devices={outputs} onChange={id => {
        engine.selectOutput(id);
        testSpeakers({ kind: 'change' });
      }} /> : <SettingsRow title="Speakers" description="This browser uses the speakers of your system." />}
      <SettingsRow title="Test your speakers" description="Plays a short sound."
        below={sound.kind === 'failed' && <Banner tone="error">The sound didn’t play. Check the speakers, or choose others.</Banner>}>
        <Button busy={!!played} onClick={() => testSpeakers({ kind: 'start', ticket: Symbol(), output })}>Play sound</Button>
      </SettingsRow>
    </SettingsGroup>
    <SettingsGroup title="Your microphone">
      <Switch label="Push to talk" checked={pushToTalk} onChange={on => engine.pushToTalk(on)}
        description="Your microphone is open only while you hold V or the talk button." />
      {processingChoices.map(({ key, label, description }) => supported?.[key] && (
        <Switch key={key} label={label} description={description} checked={processing[key]} onChange={on => {
          const next = { ...processing, [key]: on };
          engine.setProcessing(next);
          testMicrophone({ kind: 'change', ...constraints({ processing: next }) });
        }} />
      ))}
    </SettingsGroup>
  </>;
}

/** A choice of one device. What the browser gives no name gets a number. */
function DeviceRow({ title, value, devices, onChange, ref }: {
  title: 'Microphone' | 'Speakers'; value: string; devices: Device[];
  onChange: (id: string) => void; ref?: Ref<HTMLSelectElement>;
}) {
  return (
    <SettingsRow title={title}>
      {control => <Select {...control} ref={ref} value={value} onChange={event => onChange(event.target.value)}>
        <option value="">System default</option>
        {value && !devices.some(device => device.id === value) && <option disabled value={value}>Not connected</option>}
        {devices.map((device, index) => <option key={device.id} value={device.id}>{device.label || title + ' ' + (index + 1)}</option>)}
      </Select>}
    </SettingsRow>
  );
}
