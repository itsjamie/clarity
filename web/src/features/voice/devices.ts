export interface Device { id: string; label: string }

/** The microphones or speakers a person can choose. Chrome lists the choice of
 * the system again under these two IDs, which "System default" already stands for. */
export function devicesOf(kind: MediaDeviceKind, all: readonly Pick<MediaDeviceInfo, 'kind' | 'deviceId' | 'label'>[]): Device[] {
  return all.filter(device => device.kind === kind && !['', 'default', 'communications'].includes(device.deviceId))
    .map(({ deviceId: id, label }) => ({ id, label }));
}

/** Whether this browser can play a call anywhere but the speakers of the system. */
export const choosesOutput = () => typeof HTMLAudioElement !== 'undefined' && typeof HTMLAudioElement.prototype.setSinkId === 'function';
