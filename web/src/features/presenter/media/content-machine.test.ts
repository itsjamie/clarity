import { changedFraction, classifyContent, type Content } from './content-machine';

it('favors detail only after sustained stillness and restores motion without delay', () => {
  const start: Content = { kind: 'motion', still: 0 };
  let state: Content = start;
  for (let i = 0; i < 3; i++) state = classifyContent(state, 0);
  expect(state.kind).toBe('motion');
  expect(classifyContent(state, 0.05)).toEqual(start);
  state = classifyContent(state, 0.02);
  expect(state.kind).toBe('detail');
  expect(classifyContent(state, 0.05)).toBe(state);
  expect(classifyContent(state, 0.1)).toEqual(start);
});

it('ignores small color variations and alpha changes', () => {
  expect(changedFraction(new Uint8ClampedArray(8), new Uint8ClampedArray([5, 3, 6, 255, 200, 0, 0, 0]))).toBe(0.5);
});
