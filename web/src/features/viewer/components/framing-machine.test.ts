import { FIT, framingTransition, type Framing } from './framing-machine';

const actual = (zoom = 1, from: 'fit' | 'fill' = 'fit'): Framing => ({ kind: 'actual', zoom, from });

describe('framingTransition', () => {
  it('shows what was chosen', () => {
    expect(framingTransition(FIT, { kind: 'chosen', mode: 'fill' })).toEqual({ kind: 'fill' });
    expect(framingTransition(FIT, { kind: 'chosen', mode: 'actual' })).toEqual(actual());
    expect(framingTransition(actual(1.5), { kind: 'chosen', mode: 'fit' })).toEqual(FIT);
  });

  it('keeps the zoom when the current choice is chosen again', () => {
    const zoomed = actual(1.5);
    expect(framingTransition(zoomed, { kind: 'chosen', mode: 'actual' })).toBe(zoomed);
  });

  it('goes to actual size with a press, and back to where it was with the next', () => {
    const pressed = framingTransition({ kind: 'fill' }, { kind: 'pressed' });
    expect(pressed).toEqual(actual(1, 'fill'));
    expect(framingTransition(pressed, { kind: 'pressed' })).toEqual({ kind: 'fill' });
  });

  it('zooms in steps, between half and twice the size', () => {
    expect(framingTransition(actual(), { kind: 'zoomed', zoom: 1.3 })).toEqual(actual(1.25));
    expect(framingTransition(actual(), { kind: 'zoomed', zoom: 9 })).toEqual(actual(2));
    expect(framingTransition(actual(), { kind: 'zoomed', zoom: 0 })).toEqual(actual(0.5));
    expect(framingTransition(FIT, { kind: 'zoomed', zoom: 1.5 })).toBe(FIT);
  });
});
