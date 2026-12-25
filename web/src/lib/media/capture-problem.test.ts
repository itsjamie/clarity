import { captureProblem, CaptureUnsupportedError } from './capture-problem';

describe('capture problem', () => {
  it('does not call closing the browser picker a problem', () => {
    expect(captureProblem(new DOMException('Permission denied', 'NotAllowedError'))).toBeNull();
    expect(captureProblem(new DOMException(
      'The request is not allowed by the user agent or the platform in the current context.', 'NotAllowedError',
    ))).toBeNull();
  });

  it('tells a blocked computer from a picker that was closed', () => {
    expect(captureProblem(new DOMException('Permission denied by system', 'NotAllowedError'))).toBe('blocked');
    expect(captureProblem(new DOMException('Permission denied by policy', 'NotAllowedError'))).toBe('blocked');
  });

  it('names a browser that shares no screens', () => {
    expect(captureProblem(new CaptureUnsupportedError())).toBe('unsupported');
  });

  it('reports everything else as a failure', () => {
    expect(captureProblem(new DOMException('Could not start video source', 'NotReadableError'))).toBe('failed');
    expect(captureProblem(new Error('Could not start sharing for 1 viewer connection(s).'))).toBe('failed');
    expect(captureProblem('gone')).toBe('failed');
  });
});
