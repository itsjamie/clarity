/** Why the screen could not be shared, as far as the presenter can do something about it. */
export type CaptureProblem =
  /** This browser shares no screens. */
  | 'unsupported'
  /** The computer or a policy keeps the browser from capturing. */
  | 'blocked'
  | 'failed';

/** Thrown before a picker is shown when the browser has none. */
export class CaptureUnsupportedError extends Error {
  public constructor() {
    super('This browser cannot capture a screen.');
  }
}

/** `null` when the presenter closed the browser's picker: that is an answer, not a problem. */
export function captureProblem(error: unknown): CaptureProblem | null {
  if (error instanceof CaptureUnsupportedError) return 'unsupported';
  if (!(error instanceof DOMException) || error.name !== 'NotAllowedError') return 'failed';
  return /\bby (?:system|policy)\b/iu.test(error.message) ? 'blocked' : null;
}
