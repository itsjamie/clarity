import { onboardingTransition, type Onboarding } from './onboarding-machine';

const naming: Onboarding = { kind: 'naming' };

describe('the first run', () => {
  it('goes from the name to the friend code', () => {
    const creating = onboardingTransition(naming, { kind: 'submit' });
    expect(creating).toEqual({ kind: 'creating' });
    expect(onboardingTransition(creating, { kind: 'created' })).toEqual({ kind: 'done' });
  });

  it('creates one identity for a double press', () => {
    const creating = onboardingTransition(naming, { kind: 'submit' });
    expect(onboardingTransition(creating, { kind: 'submit' })).toBe(creating);
  });

  it('returns to the name with the reason after a failure', () => {
    const creating = onboardingTransition(naming, { kind: 'submit' });
    const failed = onboardingTransition(creating, { kind: 'failed', failure: 'Storage is full.' });
    expect(failed).toEqual({ kind: 'naming', failure: 'Storage is full.' });
    expect(onboardingTransition(failed, { kind: 'submit' })).toEqual({ kind: 'creating' });
  });

  it('ignores an answer that nothing waits for', () => {
    expect(onboardingTransition(naming, { kind: 'created' })).toBe(naming);
    const done: Onboarding = { kind: 'done' };
    expect(onboardingTransition(done, { kind: 'failed', failure: 'Late.' })).toBe(done);
  });
});
