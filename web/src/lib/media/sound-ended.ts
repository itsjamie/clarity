/** A browser ends the tracks of a source one after the other. */
const SOURCE_ENDS_MS = 250;

/** Tells when the sound of a source is gone while its picture goes on, for example along with the speakers. */
export function onSoundEnded(stream: MediaStream, ended: () => void): void {
  const [picture] = stream.getVideoTracks();
  stream.getAudioTracks()[0]?.addEventListener('ended', () => {
    window.setTimeout(() => { if (picture?.readyState === 'live') ended(); }, SOURCE_ENDS_MS);
  }, { once: true });
}
