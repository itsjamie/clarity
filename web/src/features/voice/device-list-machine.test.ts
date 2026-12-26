import { deviceListTransition as step, type DeviceList } from './device-list-machine';

const device = (kind: MediaDeviceKind, deviceId: string, label: string) => ({ kind, deviceId, label } as MediaDeviceInfo);
const hidden = [device('audioinput', '', ''), device('audiooutput', '', '')];
const named = [
  device('audioinput', 'default', 'Default - Headset'), device('audioinput', 'communications', 'Communications - Headset'),
  device('audioinput', 'mic', 'Headset'), device('audiooutput', 'default', 'Default - Speakers'), device('audiooutput', 'out', 'Speakers'),
  device('videoinput', 'cam', 'Camera'),
];
const listed: DeviceList = { kind: 'listed', inputs: [{ id: 'mic', label: 'Headset' }], outputs: [{ id: 'out', label: 'Speakers' }] };
const ticket = Symbol();
const asking = step({ kind: 'concealed' }, { kind: 'ask', ticket });

describe('list of devices', () => {
  it('lists each device once, and says when the browser hides them', () => {
    expect(step({ kind: 'unknown' }, { kind: 'list', devices: named })).toEqual(listed);
    expect(step({ kind: 'unknown' }, { kind: 'list', devices: hidden })).toEqual({ kind: 'concealed' });
    // Permission can also be taken away.
    expect(step(listed, { kind: 'list', devices: hidden })).toEqual({ kind: 'concealed' });
    // Without a microphone there is nothing to allow.
    expect(step({ kind: 'unknown' }, { kind: 'list', devices: [] })).toEqual({ kind: 'listed', inputs: [], outputs: [] });
  });

  it('asks only after a press, where that can help', () => {
    expect(asking).toEqual({ kind: 'asking', ticket });
    expect(step({ kind: 'refused' }, { kind: 'ask', ticket })).toEqual({ kind: 'asking', ticket });
    for (const state of [listed, { kind: 'unknown' }, asking] as const) expect(step(state, { kind: 'ask', ticket: Symbol() })).toBe(state);
  });

  it('takes the answer to its own question', () => {
    expect(step(asking, { kind: 'allowed', ticket, devices: named })).toEqual(listed);
    expect(step(asking, { kind: 'allowed', ticket, devices: hidden })).toEqual({ kind: 'concealed' });
    expect(step(asking, { kind: 'refused', ticket })).toEqual({ kind: 'refused' });
    expect(step(asking, { kind: 'refused', ticket: Symbol() })).toBe(asking);
    expect(step(asking, { kind: 'allowed', ticket: Symbol(), devices: hidden })).toBe(asking);
    expect(step(listed, { kind: 'refused', ticket })).toBe(listed);
  });

  it('ends a question and a refusal when names arrive from elsewhere, and only then', () => {
    for (const state of [asking, { kind: 'refused' }] as const) {
      expect(step(state, { kind: 'list', devices: hidden })).toBe(state);
      expect(step(state, { kind: 'list', devices: named })).toEqual(listed);
    }
  });
});
