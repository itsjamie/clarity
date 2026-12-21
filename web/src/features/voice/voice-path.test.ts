import { expect, it } from 'vitest';
import { voicePath } from './voice-path';

function report(candidateType?: string) {
  return new Map([
    ['t', { type: 'transport', id: 't', selectedCandidatePairId: 'selected' }],
    ['selected', { type: 'candidate-pair', state: 'succeeded', id: 'selected', localCandidateId: 'a', remoteCandidateId: 'b' }],
    ['a', { type: 'local-candidate', id: 'a', candidateType }],
    ['b', { type: 'remote-candidate', id: 'b', candidateType: 'host' }],
    ['unused', { type: 'local-candidate', id: 'unused', candidateType: 'relay' }],
  ]) as RTCStatsReport;
}

it('distinguishes selected TURN, direct SFU, mixed and incomplete paths', () => {
  expect(voicePath([])).toBe('unknown');
  expect(voicePath([report()])).toBe('unknown');
  expect(voicePath([report('host')])).toBe('direct');
  expect(voicePath([report('relay')])).toBe('relay');
  expect(voicePath([report('srflx'), report('relay')])).toBe('mixed');
});

it('never substitutes an old nominated pair for a missing selected pair', () => {
  const stats = new Map(report('relay'));
  stats.set('old', { ...stats.get('selected'), id: 'old', nominated: true });
  stats.delete('selected');
  expect(voicePath([stats as RTCStatsReport])).toBe('unknown');
});

it('shows a media interruption even when the last successful pair is still selected', () => {
  const reports = [report('host'), report('relay')];
  expect(voicePath(reports, ['connected', 'disconnected'])).toBe('interrupted');
  expect(voicePath([], ['failed'])).toBe('interrupted');
  expect(voicePath(reports, ['connected', 'connected'])).toBe('mixed');
  expect(voicePath([], ['new', 'connecting'])).toBe('unknown');
});
