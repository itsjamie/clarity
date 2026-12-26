// App-wide settings shared between features. Stored as one JSON object under
// `clarity:settings` in localStorage; the settings page (and anything else)
// reads and writes through this module so the key layout stays a contract.

import { findEmoji, fiveReactions } from '@/lib/emoji/emoji-list';
import type { CodecMode } from '@/lib/webrtc/codec-capability-service';
import type { CaptureMode, QualityStrategy } from '@/lib/webrtc/profiles';
import { browserStorage } from '@/lib/storage/browser-storage';
import {
  DEFAULT_CAPTURE_RESOLUTION,
  type CaptureResolution,
} from '@/lib/media/capture-resolution';

/** What someone chose for their calls. */
export interface VoiceChoices {
  /** IDs that the browser made up for this site. Empty follows the system. */
  input: string;
  output: string;
  pushToTalk: boolean;
  /** What the browser does to the microphone, by the names of its constraints. */
  processing: { echoCancellation: boolean; noiseSuppression: boolean; autoGainControl: boolean };
}

export interface AppSettings {
  /**
   * Route all WebRTC media through the TURN relay (`iceTransportPolicy:
   * 'relay'`), hiding this browser's IP from peers at the cost of latency.
   */
  forceRelay: boolean;
  /** Capture profile new presenter sessions start with. */
  captureMode: CaptureMode;
  codecMode: CodecMode;
  qualityStrategy: QualityStrategy;
  /** Resolution ceiling new presenter sessions request from the browser. */
  captureResolution: CaptureResolution;
  /** Whether new presenter sessions ask for system audio with the capture. */
  captureAudio: boolean;
  /** Whether the viewer last chose to mute shared audio. */
  viewerMuted: boolean;
  /** Viewer audio volume the user last chose, 0-100. */
  viewerVolume: number;
  /** The emoji that react in one press while the pointer is on a message, at most five. */
  quickReactions: string[];
  /** The emoji that someone wrote or reacted with last, the newest first. */
  recentEmoji: string[];
  /** Whether a GIF in a conversation plays without a press. */
  playGifs: boolean;
  voice: VoiceChoices;
}

export const APP_SETTINGS_STORAGE_KEY = 'clarity:settings';

const DEFAULT_SETTINGS: AppSettings = {
  forceRelay: false,
  captureMode: 'text',
  codecMode: 'auto',
  qualityStrategy: 'adaptive',
  captureResolution: DEFAULT_CAPTURE_RESOLUTION,
  captureAudio: true,
  viewerMuted: false,
  viewerVolume: 70,
  quickReactions: [fiveReactions.like, fiveReactions.love, fiveReactions.laugh],
  recentEmoji: [],
  playGifs: true,
  voice: {
    input: '',
    output: '',
    pushToTalk: false,
    processing: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
  },
};

/** How many quick reactions fit beside a message. */
export const QUICK_REACTIONS = 5;

type SettingsStorage = Pick<Storage, 'getItem' | 'setItem'>;

function isCaptureMode(value: unknown): value is CaptureMode {
  return value === 'text' || value === 'motion';
}

function isCaptureResolution(value: unknown): value is CaptureResolution {
  return value === '1440p' || value === '4k';
}

function isViewerVolume(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100;
}

function fields(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null ? value as Record<string, unknown> : {};
}

const flag = (value: unknown, otherwise: boolean) => typeof value === 'boolean' ? value : otherwise;
const deviceId = (value: unknown) => typeof value === 'string' && value.length <= 256 ? value : '';

/** Only emoji of the list, each once. Reactions were words until there were more than five. */
function emoji(value: unknown, otherwise: string[]): string[] {
  if (!Array.isArray(value)) return otherwise;
  const words = new Map<unknown, string>(Object.entries(fiveReactions));
  const texts = value.map((entry: unknown) => words.get(entry) ?? entry);
  return [...new Set(texts)].filter((text): text is string => typeof text === 'string' && !!findEmoji(text));
}

function voiceChoices(value: unknown): VoiceChoices {
  const { input, output, pushToTalk, processing } = fields(value);
  const { echoCancellation, noiseSuppression, autoGainControl } = fields(processing);
  const otherwise = DEFAULT_SETTINGS.voice;
  return {
    input: deviceId(input),
    output: deviceId(output),
    pushToTalk: flag(pushToTalk, otherwise.pushToTalk),
    processing: {
      echoCancellation: flag(echoCancellation, otherwise.processing.echoCancellation),
      noiseSuppression: flag(noiseSuppression, otherwise.processing.noiseSuppression),
      autoGainControl: flag(autoGainControl, otherwise.processing.autoGainControl),
    },
  };
}

export function loadAppSettings(
  storage: SettingsStorage = browserStorage('localStorage'),
): AppSettings {
  // Some browsers expose Storage but refuse the read. A groups session can
  // still start with the default devices and keep its choices in memory.
  try {
    return readAppSettings(storage);
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

function readAppSettings(storage: SettingsStorage): AppSettings {
  const raw = storage.getItem(APP_SETTINGS_STORAGE_KEY);
  if (!raw) return { ...DEFAULT_SETTINGS };
  try {
    const candidate = fields(JSON.parse(raw));
    return {
      forceRelay: flag(candidate.forceRelay, DEFAULT_SETTINGS.forceRelay),
      codecMode: candidate.codecMode === 'AV1' || candidate.codecMode === 'VP9' ||
        candidate.codecMode === 'VP8'
        ? candidate.codecMode : DEFAULT_SETTINGS.codecMode,
      qualityStrategy: candidate.qualityStrategy === 'fixed' ? 'fixed' : DEFAULT_SETTINGS.qualityStrategy,
      captureMode: isCaptureMode(candidate.captureMode)
        ? candidate.captureMode
        : DEFAULT_SETTINGS.captureMode,
      captureResolution: isCaptureResolution(candidate.captureResolution)
        ? candidate.captureResolution
        : DEFAULT_SETTINGS.captureResolution,
      captureAudio: flag(candidate.captureAudio, DEFAULT_SETTINGS.captureAudio),
      viewerMuted: flag(candidate.viewerMuted, DEFAULT_SETTINGS.viewerMuted),
      viewerVolume: isViewerVolume(candidate.viewerVolume)
        ? candidate.viewerVolume
        : DEFAULT_SETTINGS.viewerVolume,
      quickReactions: emoji(candidate.quickReactions, DEFAULT_SETTINGS.quickReactions).slice(0, QUICK_REACTIONS),
      recentEmoji: emoji(candidate.recentEmoji, DEFAULT_SETTINGS.recentEmoji),
      playGifs: flag(candidate.playGifs, DEFAULT_SETTINGS.playGifs),
      voice: voiceChoices(candidate.voice),
    };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

export function saveAppSettings(
  patch: Partial<AppSettings>,
  storage: SettingsStorage = browserStorage('localStorage'),
): AppSettings {
  // Never overwrite other choices with defaults after a failed read.
  const next = { ...readAppSettings(storage), ...patch };
  storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify(next));
  return next;
}

/**
 * Whether peer connections must use `iceTransportPolicy: 'relay'`. True when
 * the user setting is on, or when the Playwright force-relay test hook is
 * active in test builds.
 */
export function forceRelayEnabled(): boolean {
  if (
    import.meta.env.MODE === 'test' &&
    window.sessionStorage.getItem('clarity:test:force-relay') === 'enabled'
  ) {
    return true;
  }
  // A failed read must not silently allow a direct connection.
  return readAppSettings(browserStorage('localStorage')).forceRelay;
}
