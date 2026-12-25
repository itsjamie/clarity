import { devicesOf, type Device } from './devices';

/**
 * Which microphones and speakers the browser tells about, for choosing them while
 * no call uses them.
 *
 * It is `unknown` until the first list. A list with names is `listed`. Before the
 * microphone was allowed, browsers only tell that there is one, which is
 * `concealed`. Nothing asks for permission by itself: a press sends `ask`, and
 * `asking` waits for the answer with its ticket. A yes brings a list along, a no
 * is `refused` until another press. A list with names ends every other state,
 * because permission can come from elsewhere, such as the microphone test. One
 * without names never ends a question or a refusal. There is no terminal state.
 */
export type DeviceList =
  | { kind: 'unknown' }
  | { kind: 'listed'; inputs: Device[]; outputs: Device[] }
  | { kind: 'concealed' }
  | { kind: 'asking'; ticket: symbol }
  | { kind: 'refused' };

export type DeviceListEvent =
  | { kind: 'list'; devices: readonly MediaDeviceInfo[] }
  | { kind: 'ask' | 'refused'; ticket: symbol }
  | { kind: 'allowed'; ticket: symbol; devices: readonly MediaDeviceInfo[] };

export function deviceListTransition(state: DeviceList, event: DeviceListEvent): DeviceList {
  switch (event.kind) {
    case 'ask': return state.kind === 'concealed' || state.kind === 'refused' ? { kind: 'asking', ticket: event.ticket } : state;
    case 'refused': return state.kind === 'asking' && state.ticket === event.ticket ? { kind: 'refused' } : state;
    case 'list':
    case 'allowed': {
      const microphones = event.devices.filter(device => device.kind === 'audioinput');
      if (microphones.length === 0 || microphones.some(device => device.label)) {
        return { kind: 'listed', inputs: devicesOf('audioinput', event.devices), outputs: devicesOf('audiooutput', event.devices) };
      }
      const answered = event.kind === 'allowed' && state.kind === 'asking' && state.ticket === event.ticket;
      return answered || state.kind === 'unknown' || state.kind === 'listed' ? { kind: 'concealed' } : state;
    }
  }
}
