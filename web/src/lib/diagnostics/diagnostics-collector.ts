import type { WebRtcMetrics } from '@/lib/webrtc/stats-collector';

/** Export aggregate measurements only. Never include raw peer reports,
 * device labels, addresses, ICE candidates or room credentials. */
export function mediaSummary(metrics: WebRtcMetrics | null | undefined) {
  if (!metrics) return null;
  const audio = metrics.audio;
  return {
    path: metrics.candidatePath,
    codec: metrics.codec,
    bitrateKbps: metrics.bitrate === undefined ? undefined : Math.round(metrics.bitrate / 1000),
    width: metrics.frameWidth,
    height: metrics.frameHeight,
    fps: metrics.framesPerSecond,
    packetsLost: metrics.packetsLost,
    jitterMs: metrics.jitterMs,
    rttMs: metrics.roundTripTimeMs,
    audioHistory: metrics.audioHistory?.map(({ at, packetsLost, jitterMs, concealedSamples, interruptions, interruptionMs }) => ({
      ageMs: Math.round(performance.now() - at), packetsLost, jitterMs, concealedSamples,
      interruptions, interruptionMs,
    })).filter(({ ageMs }) => ageMs < 60_000),
    audio: audio && {
      packetsLost: audio.packetsLost,
      jitterMs: audio.jitterMs,
      concealedSamples: audio.concealedSamples,
      concealmentEvents: audio.concealmentEvents,
      interruptions: audio.interruptions,
      interruptionMs: audio.interruptionMs,
    },
  };
}

export interface DiagnosticEvent {
  at: string;
  type: string;
  details?: unknown;
}

export interface DiagnosticsExport {
  schemaVersion: 1;
  generatedAt: string;
  context: Record<string, unknown>;
  events: DiagnosticEvent[];
}

// Error text can echo signaling input, SDP lines or local device names.
const SENSITIVE_KEY = /secret|token|credential|password|sdp|candidate|address|ip|url|message$|name$|deviceLabel$|(?:peer|room|device|group|request)Id$|roomCode$/iu;
const IPV4 = /\b(?:\d{1,3}\.){3}\d{1,3}\b/gu;
const IPV6 = /\b[\da-f]{0,4}(?::[\da-f]{0,4}){2,}\b/giu;

export class DiagnosticsCollector {
  readonly #events: DiagnosticEvent[] = [];
  readonly #maximumEvents: number;

  public constructor(maximumEvents = 100) {
    this.#maximumEvents = maximumEvents;
  }

  public record(type: string, details?: unknown): void {
    this.#events.push({
      at: new Date().toISOString(),
      type: sanitizeString(type),
      details: sanitize(details),
    });
    while (this.#events.length > this.#maximumEvents) this.#events.shift();
  }

  public export(context: Record<string, unknown>): DiagnosticsExport {
    return {
      schemaVersion: 1,
      generatedAt: new Date().toISOString(),
      context: sanitize(context) as Record<string, unknown>,
      events: this.#events.map((event) => ({ ...event })),
    };
  }
}

function sanitize(value: unknown): unknown {
  if (typeof value === 'string') return sanitizeString(value);
  if (typeof value === 'number' || typeof value === 'boolean' || value === null) return value;
  if (Array.isArray(value)) return value.map(sanitize);
  if (typeof value === 'object' && value !== null) {
    const result: Record<string, unknown> = {};
    for (const [key, child] of Object.entries(value)) {
      result[key] = SENSITIVE_KEY.test(key) ? '[REDACTED]' : sanitize(child);
    }
    return result;
  }
  return undefined;
}

function sanitizeString(value: string): string {
  return value
    .replace(/#.*$/u, '#[REDACTED]')
    .replace(IPV4, '[IP REDACTED]')
    .replace(IPV6, '[IP REDACTED]');
}
