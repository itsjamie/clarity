import {
  classifyCandidatePair,
  type BrowserRtcReport,
  type CandidatePath,
} from './candidate-pair-classifier';

export interface WebRtcMetrics {
  audio?: {
    packetsLost?: number;
    jitterMs?: number;
    concealedSamples?: number;
    concealmentEvents?: number;
    interruptions?: number;
    interruptionMs?: number;
  };
  audioHistory?: readonly AudioSample[];
  bitrate?: number;
  frameWidth?: number;
  frameHeight?: number;
  framesPerSecond?: number;
  frames?: number;
  framesDropped?: number;
  packets?: number;
  packetsLost?: number;
  packetLossRatio?: number;
  roundTripTimeMs?: number;
  jitterMs?: number;
  availableOutgoingBitrate?: number;
  codec?: string;
  candidatePath: CandidatePath;
  localCandidateType?: string;
  remoteCandidateType?: string;
  qualityLimitationReason?: 'none' | 'cpu' | 'bandwidth' | 'other';
  sampledAt: number;
}

export type AudioSample = NonNullable<WebRtcMetrics['audio']> & { at: number };

/** Recent deltas only. Cumulative counts from earlier packet loss and
 * counter resets must not keep triggering warnings after recovery. */
export function audioIssue(history: readonly AudioSample[]): string | null {
  const last = history.at(-1);
  if (!last) return null;
  const first = history.find((point) => last.at - point.at < 6_000);
  if (!first || first === last) return null;
  if (first.interruptions !== undefined && (last.interruptions ?? 0) > first.interruptions)
    return 'Recent audio interruption';
  if (first.concealedSamples !== undefined && (last.concealedSamples ?? 0) - first.concealedSamples >= 2_400)
    return 'Audio decoder filled in missing sound';
  if ((first.jitterMs ?? 0) >= 30 && (last.jitterMs ?? 0) >= 30)
    return 'High audio jitter';
  return null;
}

interface CounterState {
  bytes: number;
  timestamp: number;
}

/** Idle permits manual samples. Start enables polling until stop invalidates
 * outstanding reads and clears the bitrate baseline. Only the latest request
 * may publish. Polling can restart and has no terminal state. */
export class WebRtcStatsCollector {
  readonly #connection: RTCPeerConnection;
  readonly #direction: 'outbound' | 'inbound';
  readonly #onMetrics: (metrics: WebRtcMetrics) => void;
  #timer: number | null = null;
  #request = 0;
  #audioHistory: AudioSample[] = [];
  #previous: CounterState | null = null;

  public constructor(
    connection: RTCPeerConnection,
    direction: 'outbound' | 'inbound',
    onMetrics: (metrics: WebRtcMetrics) => void,
  ) {
    this.#connection = connection;
    this.#direction = direction;
    this.#onMetrics = onMetrics;
  }

  public start(intervalMs = 2_000): void {
    if (this.#timer !== null) return;
    void this.sample();
    this.#timer = window.setInterval(() => void this.sample(), intervalMs);
  }

  public stop(): void {
    if (this.#timer !== null) window.clearInterval(this.#timer);
    this.#timer = null;
    this.#request++;
    this.#previous = null;
    this.#audioHistory = [];
  }

  public async sample(): Promise<WebRtcMetrics | null> {
    if (this.#connection.connectionState === 'closed') return null;
    const request = ++this.#request;
    const stats = await this.#connection.getStats().catch(() => null);
    if (!stats || request !== this.#request) return null;
    const reports: BrowserRtcReport[] = [];
    stats.forEach((report: unknown) => {
      if (isReport(report)) reports.push(report);
    });
    const primaryType = this.#direction === 'outbound' ? 'outbound-rtp' : 'inbound-rtp';
    const primary = reports.find(
      (report) => report.type === primaryType && report.kind === 'video' && report.isRemote !== true,
    );
    if (!primary) return null;
    const sampledAt = numberValue(primary.timestamp) ?? performance.now();
    const bytes = numberValue(
      this.#direction === 'outbound' ? primary.bytesSent : primary.bytesReceived,
    );
    const bitrate = calculateBitrate(this.#previous, bytes, sampledAt);
    if (bytes !== undefined) this.#previous = { bytes, timestamp: sampledAt };
    const remoteInbound = reports.find(
      (report) => report.type === 'remote-inbound-rtp' && report.kind === 'video',
    );
    const packets = numberValue(
      this.#direction === 'outbound' ? primary.packetsSent : primary.packetsReceived,
    );
    const packetsLost = numberValue(
      this.#direction === 'outbound' ? remoteInbound?.packetsLost : primary.packetsLost,
    );
    const candidate = classifyCandidatePair(reports);
    const codecId = stringValue(primary.codecId);
    const codec = codecId ? reports.find((report) => report.id === codecId) : undefined;
    const audio = reports.find((report) =>
      report.kind === 'audio' &&
      report.type === (this.#direction === 'outbound' ? 'remote-inbound-rtp' : 'inbound-rtp'),
    );
    const metrics: WebRtcMetrics = {
      audio: audio ? {
        packetsLost: numberValue(audio.packetsLost),
        jitterMs: secondsToMilliseconds(numberValue(audio.jitter)),
        concealedSamples: numberValue(audio.concealedSamples),
        concealmentEvents: numberValue(audio.concealmentEvents),
        interruptions: numberValue(audio.interruptionCount),
        interruptionMs: secondsToMilliseconds(numberValue(audio.totalInterruptionDuration)),
      } : undefined,
      bitrate,
      frameWidth: numberValue(primary.frameWidth),
      frameHeight: numberValue(primary.frameHeight),
      framesPerSecond: numberValue(primary.framesPerSecond),
      frames: numberValue(
        this.#direction === 'outbound' ? primary.framesEncoded : primary.framesDecoded,
      ),
      framesDropped: numberValue(
        this.#direction === 'outbound' ? primary.framesDroppedByEncoder : primary.framesDropped,
      ),
      packets,
      packetsLost,
      packetLossRatio:
        packets !== undefined && packetsLost !== undefined && packets + packetsLost > 0
          ? Math.max(0, packetsLost) / (packets + Math.max(0, packetsLost))
          : undefined,
      roundTripTimeMs: secondsToMilliseconds(
        numberValue(remoteInbound?.roundTripTime ?? candidatePairValue(reports, 'currentRoundTripTime')),
      ),
      jitterMs: secondsToMilliseconds(
        numberValue(this.#direction === 'outbound' ? remoteInbound?.jitter : primary.jitter),
      ),
      availableOutgoingBitrate: numberValue(
        candidatePairValue(reports, 'availableOutgoingBitrate'),
      ),
      codec: stringValue(codec?.mimeType),
      candidatePath: candidate.path,
      localCandidateType: candidate.localType,
      remoteCandidateType: candidate.remoteType,
      qualityLimitationReason: limitationValue(primary.qualityLimitationReason),
      sampledAt,
    };
    if (metrics.audio) {
      const at = performance.now();
      const prior = this.#audioHistory.at(-1);
      if ((metrics.audio.interruptions ?? Infinity) < (prior?.interruptions ?? 0) ||
          (metrics.audio.concealedSamples ?? Infinity) < (prior?.concealedSamples ?? 0)) {
        this.#audioHistory = [];
      }
      this.#audioHistory = this.#audioHistory.filter((point) => at - point.at < 60_000).slice(-119);
      this.#audioHistory.push({ at, ...metrics.audio });
      metrics.audioHistory = this.#audioHistory;
    } else {
      this.#audioHistory = [];
    }
    this.#onMetrics(metrics);
    return metrics;
  }
}

export function calculateBitrate(
  previous: CounterState | null,
  currentBytes: number | undefined,
  currentTimestamp: number,
): number | undefined {
  if (!previous || currentBytes === undefined || currentBytes < previous.bytes) return undefined;
  const elapsedMilliseconds = currentTimestamp - previous.timestamp;
  if (elapsedMilliseconds <= 0) return undefined;
  return ((currentBytes - previous.bytes) * 8 * 1_000) / elapsedMilliseconds;
}

function candidatePairValue(reports: readonly BrowserRtcReport[], key: string): unknown {
  const transport = reports.find((report) => report.type === 'transport');
  const selectedId = stringValue(transport?.selectedCandidatePairId);
  const pair = reports.find(
    (report) =>
      report.type === 'candidate-pair' &&
      (report.id === selectedId || report.selected === true || (report.nominated === true && report.state === 'succeeded')),
  );
  return pair?.[key];
}

function isReport(value: unknown): value is BrowserRtcReport {
  if (typeof value !== 'object' || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return typeof candidate.id === 'string' && typeof candidate.type === 'string';
}

function numberValue(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function stringValue(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

function secondsToMilliseconds(value: number | undefined): number | undefined {
  return value === undefined ? undefined : value * 1_000;
}

function limitationValue(value: unknown): WebRtcMetrics['qualityLimitationReason'] {
  return value === 'none' || value === 'cpu' || value === 'bandwidth' || value === 'other'
    ? value
    : undefined;
}
