import type {
  CaptureMode,
  EncodingProfile,
  QualityStrategy,
} from './profiles';
import { profilesForMode } from './profiles';

export interface AdaptationSample {
  packetLossRatio?: number;
  roundTripTimeMs?: number;
  availableOutgoingBitrate?: number;
  framesPerSecond?: number;
  qualityLimitationReason?: 'none' | 'cpu' | 'bandwidth' | 'other';
  bitrate?: number;
}

export interface AdaptationDecision {
  profile: EncodingProfile;
  changed: boolean;
  limitation: 'none' | 'cpu' | 'bandwidth' | 'network';
}

/** What the quality waits for before it goes up again. */
const RAISED_ONCE: Record<AdaptationDecision['limitation'], string> = {
  cpu: 'this computer is less busy',
  bandwidth: 'there is more bandwidth',
  network: 'the connection is steadier',
  none: 'there is more bandwidth',
};

export const ADAPTATION_POLICY = {
  unhealthySamplesToDegrade: 3,
  healthySamplesToUpgrade: 15,
  degradeCooldownMs: 10_000,
  upgradeCooldownMs: 30_000,
  longestUpgradeCooldownMs: 480_000,
  /** A better level that goes away again sooner did not last. */
  lastingUpgradeMs: 60_000,
  highPacketLossRatio: 0.05,
  healthyPacketLossRatio: 0.01,
  highRoundTripTimeMs: 500,
  healthyRoundTripTimeMs: 250,
  /** A level fits an estimate of at least this part of its rate. */
  lowBitrateRatio: 0.7,
  /** From this part on, a picture uses what it may, and may want more. */
  fullUseRatio: 0.75,
  /** The estimate that a sender at full rate reaches on a faster connection, against that rate. */
  roomAboveRate: 1.3,
  /** The estimate still rises while it beats the ones of the last ten seconds by this. */
  risingRatio: 1.05,
  recentEstimates: 5,
  smoothingFactor: 0.35,
} as const;

/**
 * Chooses the quality level for one viewer from what the browser measures every two seconds.
 *
 * Down after three limited samples in a row, and not again for ten seconds:
 * - `cpu`: the browser says this computer is too slow. One level.
 * - `network`: packets get lost or take long, both smoothed. One level.
 * - `bandwidth`: the picture wants more than the connection gives. To the level that fits.
 *
 * The browser's bandwidth estimate alone is no limit. It only rises while much is sent, so beside a
 * still page it stays near 5 Mbit/s on any connection, and every share starts far below that. It
 * counts when the picture uses most of it and it has stopped rising.
 *
 * One level up after 15 healthy samples in a row, when the picture takes less than it may or the
 * estimate has room for more. Not sooner than 30 seconds after the last change, and twice as long
 * each time a better level did not last a minute.
 *
 * A fixed strategy never changes the level. A viewer's data saver holds the lowest one over it.
 */
export class QualityAdaptationController {
  readonly #mode: CaptureMode;
  #strategy: QualityStrategy;
  #profileIndex: number;
  // A receiver can only lower its own ceiling. The adaptive index remains
  // independent, so removing a limit cannot undo a congestion downgrade.
  videoLimit: 'normal' | 'reduced' = 'normal';
  #unhealthySamples = 0;
  #healthySamples = 0;
  #lastChangeAt = Number.NEGATIVE_INFINITY;
  #lastUpgradeAt = Number.NEGATIVE_INFINITY;
  #upgradeCooldownMs: number = ADAPTATION_POLICY.upgradeCooldownMs;
  #averageLoss: number | undefined;
  #averageRtt: number | undefined;
  #averageBitrate: number | undefined;
  #recentEstimates: readonly number[] = [];
  /** What it was when the quality last went down. */
  #loweredBy: AdaptationDecision['limitation'] = 'none';

  public constructor(
    mode: CaptureMode,
    strategy: QualityStrategy = 'adaptive',
    initialProfileIndex = 0,
  ) {
    this.#mode = mode;
    this.#strategy = strategy;
    this.#profileIndex = Math.max(
      0,
      Math.min(initialProfileIndex, profilesForMode(mode).length - 1),
    );
  }

  public get profile(): EncodingProfile {
    const profiles = profilesForMode(this.#mode);
    const profile = this.videoLimit === 'reduced' ? profiles.at(-1) : profiles[this.#profileIndex];
    if (!profile) throw new Error('Adaptation profile is unavailable.');
    return profile;
  }

  /** Why the quality is not the best there is, or `null` while it is. */
  public get note(): string | null {
    if (this.videoLimit === 'reduced') return 'They turned on Save bandwidth.';
    if (this.#strategy === 'fixed') return 'Adapting to slow connections is off.';
    return this.#profileIndex === 0 ? null : `The quality is lower until ${RAISED_ONCE[this.#loweredBy]}.`;
  }

  public clone(): QualityAdaptationController {
    const copy = new QualityAdaptationController(
      this.#mode,
      this.#strategy,
      this.#profileIndex,
    );
    copy.videoLimit = this.videoLimit;
    copy.#unhealthySamples = this.#unhealthySamples;
    copy.#healthySamples = this.#healthySamples;
    copy.#lastChangeAt = this.#lastChangeAt;
    copy.#lastUpgradeAt = this.#lastUpgradeAt;
    copy.#upgradeCooldownMs = this.#upgradeCooldownMs;
    copy.#averageLoss = this.#averageLoss;
    copy.#averageRtt = this.#averageRtt;
    copy.#averageBitrate = this.#averageBitrate;
    copy.#recentEstimates = this.#recentEstimates;
    copy.#loweredBy = this.#loweredBy;
    return copy;
  }

  public setStrategy(strategy: QualityStrategy): void {
    this.#strategy = strategy;
    this.#unhealthySamples = 0;
    this.#healthySamples = 0;
  }

  public setFixedProfile(index: number): EncodingProfile {
    this.#profileIndex = Math.max(0, Math.min(index, profilesForMode(this.#mode).length - 1));
    return this.profile;
  }

  /** Starts to measure again, for another picture on the same connection. */
  public reset(): void {
    this.#unhealthySamples = 0;
    this.#healthySamples = 0;
    this.#averageLoss = undefined;
    this.#averageRtt = undefined;
    this.#averageBitrate = undefined;
    this.#recentEstimates = [];
  }

  public evaluate(sample: AdaptationSample, nowMs: number): AdaptationDecision {
    this.#averageLoss = smooth(this.#averageLoss, sample.packetLossRatio);
    this.#averageRtt = smooth(this.#averageRtt, sample.roundTripTimeMs);
    this.#averageBitrate = smooth(this.#averageBitrate, sample.bitrate);
    const limitation = this.#limitation(sample);
    if (sample.availableOutgoingBitrate !== undefined) {
      this.#recentEstimates = [...this.#recentEstimates, sample.availableOutgoingBitrate]
        .slice(-ADAPTATION_POLICY.recentEstimates);
    }
    if (this.#strategy === 'fixed') {
      return { profile: this.profile, changed: false, limitation };
    }

    this.#unhealthySamples = limitation === 'none' ? 0 : this.#unhealthySamples + 1;
    this.#healthySamples = limitation === 'none' && this.#isHealthy(sample) ? this.#healthySamples + 1 : 0;

    const last = profilesForMode(this.#mode).length - 1;
    if (
      this.#unhealthySamples >= ADAPTATION_POLICY.unhealthySamplesToDegrade &&
      this.#profileIndex < last &&
      nowMs - this.#lastChangeAt >= ADAPTATION_POLICY.degradeCooldownMs
    ) {
      const lasted = nowMs - this.#lastUpgradeAt >= ADAPTATION_POLICY.lastingUpgradeMs;
      this.#upgradeCooldownMs = lasted
        ? ADAPTATION_POLICY.upgradeCooldownMs
        : Math.min(this.#upgradeCooldownMs * 2, ADAPTATION_POLICY.longestUpgradeCooldownMs);
      this.#loweredBy = limitation;
      this.#change(limitation === 'bandwidth' ? this.#fitting(sample) : this.#profileIndex + 1, nowMs);
      return { profile: this.profile, changed: true, limitation };
    }

    if (
      this.#healthySamples >= ADAPTATION_POLICY.healthySamplesToUpgrade &&
      this.#profileIndex > 0 &&
      nowMs - this.#lastChangeAt >= this.#upgradeCooldownMs &&
      this.#hasRoom(sample)
    ) {
      this.#lastUpgradeAt = nowMs;
      this.#change(this.#profileIndex - 1, nowMs);
      return { profile: this.profile, changed: true, limitation: 'none' };
    }

    return { profile: this.profile, changed: false, limitation };
  }

  #change(profileIndex: number, nowMs: number): void {
    this.#profileIndex = profileIndex;
    this.#lastChangeAt = nowMs;
    this.#unhealthySamples = 0;
    this.#healthySamples = 0;
  }

  #limitation(sample: AdaptationSample): AdaptationDecision['limitation'] {
    if (sample.qualityLimitationReason === 'cpu') return 'cpu';
    if (this.#wantsMoreBandwidth(sample)) return 'bandwidth';
    const slow =
      (this.#averageLoss ?? 0) > ADAPTATION_POLICY.highPacketLossRatio ||
      (this.#averageRtt ?? 0) > ADAPTATION_POLICY.highRoundTripTimeMs;
    return slow ? 'network' : 'none';
  }

  #wantsMoreBandwidth({ availableOutgoingBitrate: estimate, qualityLimitationReason }: AdaptationSample): boolean {
    const limited = qualityLimitationReason === 'bandwidth';
    if (estimate === undefined) return limited;
    const rises = estimate > Math.max(0, ...this.#recentEstimates) * ADAPTATION_POLICY.risingRatio;
    return !rises && this.#uses(estimate) && (limited || !fits(this.profile, estimate));
  }

  /** Whether the picture takes about all of this rate. */
  #uses(rate: number): boolean {
    return (this.#averageBitrate ?? 0) >= rate * ADAPTATION_POLICY.fullUseRatio;
  }

  /** The next lower level that fits the estimate, or the lowest. */
  #fitting({ availableOutgoingBitrate: estimate = Number.POSITIVE_INFINITY }: AdaptationSample): number {
    const profiles = profilesForMode(this.#mode);
    const index = profiles.findIndex((profile, at) => at > this.#profileIndex && fits(profile, estimate));
    return index === -1 ? profiles.length - 1 : index;
  }

  /** Whether the next better level is worth a try. */
  #hasRoom({ availableOutgoingBitrate: estimate }: AdaptationSample): boolean {
    const next = profilesForMode(this.#mode)[this.#profileIndex - 1];
    if (!next) return false;
    if (estimate === undefined) return true;
    const rate = this.profile.maxBitrate;
    if (!this.#uses(Math.min(rate, estimate))) return true;
    return estimate >= rate * ADAPTATION_POLICY.roomAboveRate && fits(next, estimate);
  }

  #isHealthy(sample: AdaptationSample): boolean {
    return (
      (this.#averageLoss === undefined || this.#averageLoss < ADAPTATION_POLICY.healthyPacketLossRatio) &&
      (this.#averageRtt === undefined || this.#averageRtt < ADAPTATION_POLICY.healthyRoundTripTimeMs) &&
      (sample.qualityLimitationReason === undefined || sample.qualityLimitationReason === 'none')
    );
  }
}

function fits(profile: EncodingProfile, estimate: number): boolean {
  return estimate >= profile.maxBitrate * ADAPTATION_POLICY.lowBitrateRatio;
}

function smooth(previous: number | undefined, current: number | undefined): number | undefined {
  if (current === undefined) return previous;
  if (previous === undefined) return current;
  return previous + ADAPTATION_POLICY.smoothingFactor * (current - previous);
}
