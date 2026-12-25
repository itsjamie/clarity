import { QualityAdaptationController, type AdaptationSample } from '@/lib/webrtc/quality-adaptation';

import {
  GOOD_CONNECTION,
  atBestLevel,
  isWeak,
  strengthTransition,
  type ConnectionStrength,
  type StrengthEvent,
} from './connection-strength-machine';

type Limitation = Extract<StrengthEvent, { type: 'MEASURED' }>['limitation'];

const good = (limited: number): ConnectionStrength => ({ kind: 'good', limited });
const slow: ConnectionStrength = { kind: 'slow' };
const lowered: ConnectionStrength = { kind: 'lowered' };

const measured = (limitation: Limitation, changed = false, best = false): StrengthEvent =>
  ({ type: 'MEASURED', limitation, changed, best });
const restarted = (best: boolean): StrengthEvent => ({ type: 'RESTARTED', best });

describe('the strength of a connection', () => {
  it.each<[string, ConnectionStrength, StrengthEvent, ConnectionStrength]>([
    ['counts a measurement that bandwidth limits', good(0), measured('bandwidth'), good(1)],
    ['counts a measurement that the network limits', good(1), measured('network'), good(2)],
    ['is slow from the third in a row', good(2), measured('bandwidth'), slow],
    ['stays slow while they go on', slow, measured('network'), slow],
    ['starts over after one without a limit', good(2), measured('none'), good(0)],
    ['is good again after one without a limit', slow, measured('none'), good(0)],
    ['does not count a busy computer', good(2), measured('cpu'), good(0)],
    ['is good again once only the computer is busy', slow, measured('cpu'), good(0)],

    ['cost a level', good(2), measured('bandwidth', true), lowered],
    ['cost a level after a while', slow, measured('network', true), lowered],
    ['cost another level', lowered, measured('network', true), lowered],
    ['did not cost the level that the computer did', good(2), measured('cpu', true), good(0)],
    ['is not to blame once the computer costs a level', lowered, measured('cpu', true), good(0)],

    ['waits for the level it cost', lowered, measured('none'), lowered],
    ['waits on while only a part is back', lowered, measured('none', true), lowered],
    ['is good again with the best level', lowered, measured('none', true, true), good(0)],
    ['counts from the start after the best level came back', lowered, measured('bandwidth', false, true), good(1)],

    ['starts over with another picture', good(2), restarted(true), good(0)],
    ['is no longer slow with another picture', slow, restarted(false), good(0)],
    ['keeps the level it cost with another picture', lowered, restarted(false), lowered],
    ['is good again when the best level is set', lowered, restarted(true), good(0)],
  ])('%s', (_what, state, event, next) => {
    expect(strengthTransition(state, event)).toEqual(next);
  });

  it('shows as weak in every state but good', () => {
    expect([good(0), good(2), slow, lowered].map(isWeak)).toEqual([false, false, true, true]);
  });
});

/** Follows one viewer, with a measurement every two seconds. */
function viewer(controller: QualityAdaptationController) {
  let strength = GOOD_CONNECTION;
  let at = 0;
  return {
    weak: () => isWeak(strength),
    measure(sample: AdaptationSample, times = 1) {
      for (; times > 0; times -= 1, at += 2_000) {
        const { changed, limitation } = controller.evaluate(sample, at);
        strength = strengthTransition(strength, { type: 'MEASURED', changed, limitation, best: atBestLevel(controller) });
      }
    },
    restart() {
      strength = strengthTransition(strength, { type: 'RESTARTED', best: atBestLevel(controller) });
    },
  };
}

const Mbps = 1_000_000;
/** On a connection without loss or delay. Rates are in Mbit/s. */
const rates = (bitrate: number | undefined, estimate: number, qualityLimitationReason: AdaptationSample['qualityLimitationReason'] = 'none'): AdaptationSample => ({
  bitrate: bitrate === undefined ? undefined : bitrate * Mbps,
  availableOutgoingBitrate: estimate * Mbps,
  packetLossRatio: 0,
  roundTripTimeMs: 20,
  qualityLimitationReason,
});
const clean: AdaptationSample = { packetLossRatio: 0, roundTripTimeMs: 20, qualityLimitationReason: 'none' };

describe('a weak connection, with the quality adaptation', () => {
  it.each<[string, AdaptationSample]>([
    ['loses packets', { packetLossRatio: 0.1 }],
    ['takes long to answer', { roundTripTimeMs: 600 }],
  ])('is one that %s for a while, until the level it cost is back', (_what, bad) => {
    const controller = new QualityAdaptationController('text');
    const { measure, weak } = viewer(controller);
    measure(bad, 2);
    expect(weak()).toBe(false);
    measure(bad);
    expect(controller.profile.level).toBe('medium');
    expect(weak()).toBe(true);
    let measurements = 0;
    for (; controller.profile.level !== 'high'; measurements += 1) {
      expect(weak()).toBe(true);
      expect(measurements).toBeLessThan(100);
      measure(clean);
    }
    expect(weak()).toBe(false);
  });

  // Measured with Chrome 161 and a 1440p browser tab.
  it('is not the slow start of a share', () => {
    const { measure, weak } = viewer(new QualityAdaptationController('text'));
    for (const sample of [rates(undefined, 1.9, 'bandwidth'), rates(0.15, 1.9, 'bandwidth'), rates(0.13, 1.9, 'bandwidth')]) {
      measure(sample);
      expect(weak()).toBe(false);
    }
    for (let round = 0; round < 50; round += 1) {
      for (const [bitrate, estimate] of [[0.15, 5.5], [0.13, 5.7], [0.09, 5.2], [0.02, 4.9], [0.44, 5.8], [0, 5.4]] as const) {
        measure(rates(bitrate, estimate));
        expect(weak()).toBe(false);
      }
    }
  });

  it('is one that is too slow for the picture', () => {
    const { measure, weak } = viewer(new QualityAdaptationController('text'));
    for (const [bitrate, estimate] of [[undefined, 3.2], [2.4, 4], [3.2, 4.2]] as const) measure(rates(bitrate, estimate));
    expect(weak()).toBe(false);
    for (let round = 0; round < 20; round += 1) {
      for (const [bitrate, estimate] of [[3.4, 4.2], [3.1, 4.1], [3.6, 3.5], [3.5, 3.7], [3.4, 3.9], [3.6, 4]] as const) measure(rates(bitrate, estimate));
    }
    expect(weak()).toBe(true);
  });

  it('is one that stays too slow for the lowest level', () => {
    const { measure, weak } = viewer(new QualityAdaptationController('text', 'adaptive', 3));
    measure(rates(0.8, 1, 'bandwidth'), 2);
    expect(weak()).toBe(false);
    measure(rates(0.8, 1, 'bandwidth'), 2);
    expect(weak()).toBe(true);
    measure(rates(0.1, 5));
    // The lowest level is all that was there, and it goes through.
    expect(weak()).toBe(false);
  });

  it('shows also while the quality never adapts, and starts over once it does', () => {
    const controller = new QualityAdaptationController('text', 'fixed');
    const { measure, weak, restart } = viewer(controller);
    measure({ packetLossRatio: 0.1 }, 3);
    expect(weak()).toBe(true);
    controller.setStrategy('adaptive');
    restart();
    expect(weak()).toBe(false);
  });

  it('is not what a busy computer is about', () => {
    const controller = new QualityAdaptationController('text');
    const { measure, weak } = viewer(controller);
    measure({ qualityLimitationReason: 'cpu' }, 4);
    expect(controller.profile.level).not.toBe('high');
    expect(weak()).toBe(false);
  });

  it('is over once the level is back, also while data saver shows the lowest', () => {
    const controller = new QualityAdaptationController('text');
    const { measure, weak } = viewer(controller);
    controller.videoLimit = 'reduced';
    measure(clean, 3);
    expect(controller.profile.level).toBe('low');
    expect(weak()).toBe(false);
    measure({ packetLossRatio: 0.1 }, 10);
    expect(weak()).toBe(true);
    measure(clean, 200);
    expect(controller.profile.level).toBe('low');
    expect(weak()).toBe(false);
    controller.videoLimit = 'normal';
    expect(controller.profile.level).toBe('high');
  });
});
