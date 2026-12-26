const NONE = 'This browser can’t share any.';

/** What it takes that the source you pick next brings its sound. */
export const soundHint = () => (capturesSound() ? 'Turn on sound in the browser as well when you pick a source.' : NONE);

/** Says that sound was wanted and the source came without, and what helps. */
export const soundMissing = () => 'Shared without sound. '
  + (capturesSound() ? 'Change the source, and turn on sound in the browser as well.' : NONE);

/** A browser that captures no sound, such as Firefox, does not know this setting for it either. */
export function capturesSound(): boolean {
  const known = navigator.mediaDevices?.getSupportedConstraints?.();
  return !known || 'suppressLocalAudioPlayback' in known;
}
