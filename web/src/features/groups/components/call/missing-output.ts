import type { VoiceSnapshot } from '@/features/voice/voice-engine';

/** The chosen speakers, when they are gone. */
export function missingOutput({ supportsOutput, output, outputs }: Pick<VoiceSnapshot, 'supportsOutput' | 'output' | 'outputs'>) {
  return supportsOutput && !!output && !outputs.some(device => device.id === output);
}
