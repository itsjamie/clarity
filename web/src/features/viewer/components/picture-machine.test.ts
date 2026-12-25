import { NO_PICTURE, pictureTransition, type Picture, type PictureEvent } from './picture-machine';

const stream = { id: 'first' } as MediaStream;
const later = { id: 'second' } as MediaStream;
const frame: PictureEvent = { kind: 'frame', stream, width: 1920, height: 1080 };
const SHOWING: Picture = { kind: 'showing', stream, width: 1920, height: 1080 };

function run(...events: PictureEvent[]): Picture {
  return events.reduce(pictureTransition, NO_PICTURE);
}

describe('viewer picture', () => {
  it('shows a picture from its first frame, not from the stream arriving', () => {
    const waiting = run({ kind: 'given', stream });
    expect(waiting).toEqual({ kind: 'waiting', stream });
    expect(pictureTransition(waiting, { ...frame, width: 0, height: 0 })).toBe(waiting);
    expect(pictureTransition(waiting, frame)).toEqual(SHOWING);
  });

  it('follows the size of what is shared', () => {
    const showing = run({ kind: 'given', stream }, frame);
    expect(pictureTransition(showing, frame)).toBe(showing);
    expect(pictureTransition(showing, { ...frame, width: 800, height: 600 }))
      .toEqual({ kind: 'showing', stream, width: 800, height: 600 });
  });

  it('waits for a new frame after sharing stopped, whatever was left on the screen', () => {
    const stopped = run({ kind: 'given', stream }, frame, { kind: 'given', stream: null });
    expect(stopped).toEqual(NO_PICTURE);
    expect(pictureTransition(stopped, frame)).toBe(stopped);
    expect(run({ kind: 'given', stream }, frame, { kind: 'given', stream })).toEqual({ kind: 'waiting', stream });
  });

  it('is held while the browser wants a tap, and waits again after one', () => {
    const held = run({ kind: 'given', stream }, { kind: 'refused', stream });
    expect(held).toEqual({ kind: 'held', stream });
    expect(pictureTransition(held, { kind: 'started', stream })).toEqual({ kind: 'waiting', stream });
    expect(pictureTransition(held, frame)).toEqual(SHOWING);
    const showing = run({ kind: 'given', stream }, frame);
    expect(pictureTransition(showing, { kind: 'refused', stream })).toBe(showing);
    expect(pictureTransition(showing, { kind: 'started', stream })).toBe(showing);
  });

  it('ignores late events of a stream it no longer holds', () => {
    const replaced = run({ kind: 'given', stream }, { kind: 'given', stream: later });
    for (const event of [frame, { kind: 'refused', stream }, { kind: 'started', stream }] satisfies PictureEvent[]) {
      expect(pictureTransition(replaced, event)).toBe(replaced);
    }
  });
});
