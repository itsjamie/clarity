import { STAGE_PAGE, stageViewTransition, type StageView, type StageViewEvent } from './stage-view-machine';

const run = (view: StageView, ...events: StageViewEvent['kind'][]) =>
  events.reduce<StageView>((current, kind) => stageViewTransition(current, { kind }), view);

describe('stage view', () => {
  it('goes into theatre and out again, with the toggle or Esc', () => {
    expect(run(STAGE_PAGE, 'toggle')).toEqual({ kind: 'theatre' });
    expect(run(STAGE_PAGE, 'toggle', 'toggle')).toEqual(STAGE_PAGE);
    expect(run(STAGE_PAGE, 'toggle', 'escape')).toEqual(STAGE_PAGE);
  });

  it('comes back from full screen to where it was', () => {
    expect(run(STAGE_PAGE, 'entered', 'left')).toEqual(STAGE_PAGE);
    expect(run(STAGE_PAGE, 'toggle', 'entered', 'left')).toEqual({ kind: 'theatre' });
  });

  it('ignores the theatre toggle and Esc in full screen, which the browser ends', () => {
    const fullscreen = run(STAGE_PAGE, 'entered');
    expect(run(fullscreen, 'toggle')).toBe(fullscreen);
    expect(run(fullscreen, 'escape')).toBe(fullscreen);
    expect(run(fullscreen, 'entered')).toBe(fullscreen);
  });

  it('ignores Esc and a late report on the page', () => {
    expect(run(STAGE_PAGE, 'escape')).toBe(STAGE_PAGE);
    expect(run(STAGE_PAGE, 'left')).toBe(STAGE_PAGE);
  });
});
