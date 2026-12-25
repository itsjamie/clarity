import { QualityAdaptationController, type AdaptationSample } from './quality-adaptation';

const Mbps = 1_000_000;

/** Two seconds apart, on a connection without loss or delay. Rates are in Mbit/s. */
function play(
  controller: QualityAdaptationController,
  samples: readonly (readonly [bitrate: number | undefined, estimate: number, reason?: AdaptationSample['qualityLimitationReason']])[],
  from = 0,
) {
  const levels: string[] = [];
  samples.forEach(([bitrate, estimate, qualityLimitationReason = 'none'], index) => {
    const { profile, changed } = controller.evaluate({
      packetLossRatio: 0,
      roundTripTimeMs: 20,
      bitrate: bitrate === undefined ? undefined : bitrate * Mbps,
      availableOutgoingBitrate: estimate * Mbps,
      qualityLimitationReason,
    }, from + index * 2_000);
    if (changed) levels.push(`${index * 2}s ${profile.level}`);
  });
  return levels;
}

function repeat<T>(samples: readonly T[], times: number): T[] {
  return Array.from({ length: times }, () => samples).flat();
}

describe('quality adaptation', () => {
  it('does not react to one bad sample and degrades one profile after three', () => {
    const controller = new QualityAdaptationController('text');
    expect(controller.evaluate({ packetLossRatio: 0.1 }, 0).changed).toBe(false);
    expect(controller.evaluate({ packetLossRatio: 0.1 }, 2_000).changed).toBe(false);
    const decision = controller.evaluate({ packetLossRatio: 0.1 }, 10_000);
    expect(decision.changed).toBe(true);
    expect(decision.profile.id).toBe('text-medium');
  });

  it('clones the accumulated adaptation state independently', () => {
    const controller = new QualityAdaptationController('text');
    controller.evaluate({ packetLossRatio: 0.1 }, 0);
    controller.evaluate({ packetLossRatio: 0.1 }, 2_000);
    const snapshot = controller.clone();

    controller.reset();

    expect(snapshot.evaluate({ packetLossRatio: 0.1 }, 10_000).profile.id).toBe('text-medium');
    expect(controller.evaluate({ packetLossRatio: 0.1 }, 10_000).profile.id).toBe('text-high');
  });

  it('requires sustained health and an upgrade cooldown', () => {
    const controller = new QualityAdaptationController('motion', 'adaptive', 1);
    let changed = false;
    for (let index = 0; index < 15; index += 1) {
      changed = controller.evaluate(
        { packetLossRatio: 0, roundTripTimeMs: 30, framesPerSecond: 60, bitrate: 10_000_000, availableOutgoingBitrate: 30_000_000, qualityLimitationReason: 'none' },
        30_000 + index * 2_000,
      ).changed;
    }
    expect(changed).toBe(true);
    expect(controller.profile.id).toBe('motion-high');
  });

  it('never automatically changes a fixed profile', () => {
    const controller = new QualityAdaptationController('text', 'fixed');
    for (let index = 0; index < 10; index += 1) {
      expect(controller.evaluate({ qualityLimitationReason: 'cpu' }, index * 20_000).changed).toBe(false);
    }
    expect(controller.profile.id).toBe('text-high');
  });

  it('explains a lower quality for as long as it lasts', () => {
    const controller = new QualityAdaptationController('text');
    expect(controller.note).toBeNull();
    for (const at of [0, 2_000, 4_000]) controller.evaluate({ qualityLimitationReason: 'cpu' }, at);
    expect(controller.note).toBe('The quality is lower until this computer is less busy.');
    controller.evaluate({ qualityLimitationReason: 'none' }, 6_000);
    expect(controller.note).toBe('The quality is lower until this computer is less busy.');
    expect(controller.clone().note).toBe(controller.note);
  });

  it('says nothing about a connection that is not yet known to be too slow', () => {
    const controller = new QualityAdaptationController('text');
    controller.evaluate({ availableOutgoingBitrate: 1_000_000 }, 0);
    expect(controller.note).toBeNull();
  });

  it('names the choice that holds the quality down', () => {
    const controller = new QualityAdaptationController('text', 'fixed');
    expect(controller.note).toBe('Adapting to slow connections is off.');
    controller.videoLimit = 'reduced';
    expect(controller.note).toBe('They turned on Save bandwidth.');
  });

  it('keeps high quality for static content when no pressure signal is present', () => {
    const controller = new QualityAdaptationController('text');
    for (let index = 0; index < 6; index += 1) {
      const decision = controller.evaluate(
        {
          packetLossRatio: 0,
          roundTripTimeMs: 20,
          framesPerSecond: 0,
          bitrate: 0,
          availableOutgoingBitrate: 30_000_000,
          qualityLimitationReason: 'none',
        },
        index * 10_000,
      );
      expect(decision.changed).toBe(false);
      expect(decision.profile.id).toBe('text-high');
    }
  });
});

// Measured with Chrome 161 and a 1440p browser tab.
describe('the bandwidth estimate', () => {
  it('leaves a still page sharp, though the estimate stays low on a fast connection', () => {
    const controller = new QualityAdaptationController('text');
    const still = [[0.15, 5.5], [0.13, 5.7], [0.09, 5.2], [0.02, 4.9], [0.44, 5.8], [0, 5.4]] as const;
    expect(play(controller, [[undefined, 1.9, 'bandwidth'], [0.15, 1.9, 'bandwidth'], [0.13, 1.9, 'bandwidth'], ...repeat(still, 100)])).toEqual([]);
  });

  it('leaves a new moving picture alone while the estimate still rises', () => {
    const controller = new QualityAdaptationController('motion');
    const rise = [[undefined, 1.5], [1.2, 2.9], [2.6, 4.4], [4.1, 5.7], [5.2, 6.7], [6, 9.1], [8.5, 12.5], [11, 16.3], [14, 18.5], [17, 23], [22, 28]] as const;
    expect(play(controller, rise)).toEqual([]);
  });

  it('goes straight to the level that fits a slow connection, and stays there', () => {
    const controller = new QualityAdaptationController('text');
    const slow = [[3.4, 4.2], [3.1, 4.1], [3.6, 3.5], [3.5, 3.7], [3.4, 3.9], [3.6, 4]] as const;
    const levels = play(controller, [[undefined, 3.2], [2.4, 4], [3.2, 4.2], ...repeat(slow, 40)]);
    expect(levels).toEqual(['14s low']);
    expect(controller.note).toBe('The quality is lower until there is more bandwidth.');
  });

  it('gives the best quality back when the picture needs little of a slow connection', () => {
    const controller = new QualityAdaptationController('text', 'adaptive', 3);
    expect(play(controller, repeat([[0.02, 3.5], [0.4, 2.7]], 50)))
      .toEqual(['28s constrained', '58s medium', '88s high']);
  });

  it('gives the best quality back on a fast connection while much is moving', () => {
    const controller = new QualityAdaptationController('motion', 'adaptive', 3);
    const levels: string[] = [];
    for (let at = 0; at < 120; at += 2) {
      // The estimate goes no further than about half above what is sent.
      const rate = controller.profile.maxBitrate / Mbps;
      levels.push(...play(controller, [[rate, rate * (at % 4 === 0 ? 1.1 : 1.45)]], at * 1_000).map((level) => level.replace('0s', `${at}s`)));
    }
    expect(levels).toEqual(['30s constrained', '62s medium', '94s high']);
  });
});

it('waits twice as long each time a better level did not last', () => {
  const controller = new QualityAdaptationController('text');
  // At the best level this computer is too slow, one level down it is not.
  const changes: number[] = [];
  for (let at = 0; at < 400_000; at += 2_000) {
    const tooSlow = controller.profile.level === 'high';
    if (controller.evaluate({ qualityLimitationReason: tooSlow ? 'cpu' : 'none' }, at).changed) changes.push(at / 1_000);
  }
  const waits = changes.slice(1).map((at, index) => at - (changes[index] ?? 0));
  expect(waits).toEqual([30, 10, 60, 10, 120, 10]);
});

it('lets one viewer cap video without resetting the adaptive or fixed profile', () => {
  const normal = new QualityAdaptationController('motion', 'adaptive', 2);
  const limited = normal.clone();
  limited.videoLimit = 'reduced';
  expect(limited.profile.id).toBe('motion-low');
  expect(limited.clone().profile.id).toBe('motion-low');
  expect(normal.profile.id).toBe('motion-constrained');
  limited.videoLimit = 'normal';
  expect(limited.profile.id).toBe('motion-constrained');
  limited.videoLimit = 'reduced';
  limited.setStrategy('fixed');
  expect(limited.setFixedProfile(0).id).toBe('motion-low');
});
