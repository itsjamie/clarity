/**
 * The first run. Naming asks for a name. Submit creates the identity, and a
 * second submit meanwhile does nothing. A failure returns to naming with the
 * reason. Done shows the friend code before Home, and is terminal. An identity
 * that was here before never enters this, so it goes straight Home.
 */
export type Onboarding =
  | { kind: 'naming'; failure?: string }
  | { kind: 'creating' }
  | { kind: 'done' };

export type OnboardingEvent = { kind: 'submit' | 'created' } | { kind: 'failed'; failure: string };

export function onboardingTransition(state: Onboarding, event: OnboardingEvent): Onboarding {
  switch (event.kind) {
    case 'submit': return state.kind === 'naming' ? { kind: 'creating' } : state;
    case 'created': return state.kind === 'creating' ? { kind: 'done' } : state;
    case 'failed': return state.kind === 'creating' ? { kind: 'naming', failure: event.failure } : state;
  }
}
