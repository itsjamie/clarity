import {
  identityTransition,
  initialIdentityState,
  isIntroduced,
  type IdentityEvent,
  type IdentityState,
} from './identity-machine';

const names = { displayName: 'Jamie', deviceLabel: 'Laptop', nameExplained: false };
const adopted: IdentityEvent = {
  type: 'adopted',
  friendCode: 'clr-AAAA-BBBB',
  publicKeyBase64: 'cHVibGlj',
  createdAt: 1,
};

function ready(): IdentityState {
  return identityTransition(initialIdentityState(names), adopted);
}

describe('identity machine', () => {
  it('starts loading with names and no keys', () => {
    expect(initialIdentityState(names)).toEqual({
      status: 'loading',
      ...names,
      friendCode: null,
      publicKeyBase64: null,
      createdAt: null,
    });
  });

  it('is ready with every key field once keys are adopted', () => {
    expect(ready()).toEqual({
      status: 'ready',
      ...names,
      friendCode: 'clr-AAAA-BBBB',
      publicKeyBase64: 'cHVibGlj',
      createdAt: 1,
    });
  });

  it('is absent or unsupported when a load finds no keys', () => {
    const loading = initialIdentityState(names);
    expect(identityTransition(loading, { type: 'missing', supported: true }).status).toBe('absent');
    expect(identityTransition(loading, { type: 'missing', supported: false }).status).toBe('unsupported');
  });

  it('is unsupported when the first key cannot be generated', () => {
    const absent = identityTransition(initialIdentityState(names), { type: 'missing', supported: true });
    expect(identityTransition(absent, { type: 'key-generation-failed' })).toMatchObject({
      status: 'unsupported',
      friendCode: null,
    });
  });

  it('keeps a ready identity when a rotation cannot generate a key', () => {
    const identity = ready();
    expect(identityTransition(identity, { type: 'key-generation-failed' })).toBe(identity);
  });

  it('keeps an identity created while a load was still looking', () => {
    const identity = ready();
    expect(identityTransition(identity, { type: 'missing', supported: true })).toBe(identity);
  });

  it('adopts a rotation’s new keys and renames in any state', () => {
    const rotated = identityTransition(ready(), { ...adopted, friendCode: 'clr-CCCC-DDDD', createdAt: 2 });
    expect(rotated).toMatchObject({ status: 'ready', friendCode: 'clr-CCCC-DDDD', createdAt: 2 });
    expect(identityTransition(rotated, { type: 'renamed', displayName: 'Mara' }))
      .toMatchObject({ status: 'ready', displayName: 'Mara', deviceLabel: 'Laptop' });
    const loading = initialIdentityState(names);
    expect(identityTransition(loading, { type: 'renamed', deviceLabel: 'Laptop' })).toBe(loading);
  });

  it('keeps in every state whether its owner knows who sees the name', () => {
    const told = identityTransition(initialIdentityState(names), { type: 'renamed', nameExplained: true });
    for (const event of [adopted, { type: 'missing', supported: true }, { type: 'key-generation-failed' }, { type: 'renamed', displayName: 'Mara' }] satisfies IdentityEvent[]) {
      expect(identityTransition(told, event).nameExplained).toBe(true);
      expect(identityTransition(initialIdentityState(names), event).nameExplained).toBe(false);
    }
    expect(identityTransition(told, { type: 'renamed', nameExplained: true })).toBe(told);
  });

  it('tells a name that somebody took back from one that nobody was asked for', () => {
    const unasked = identityTransition(ready(), { type: 'renamed', displayName: null });
    expect(unasked).toMatchObject({ status: 'ready', displayName: null, deviceLabel: 'Laptop' });
    expect(identityTransition(unasked, { type: 'renamed', deviceLabel: 'Studio' })).toMatchObject({ displayName: null });
    expect(isIntroduced(unasked)).toBe(false);
    expect(isIntroduced(identityTransition(unasked, { type: 'renamed', displayName: '' }))).toBe(true);
    expect(isIntroduced(ready())).toBe(true);
    expect(isIntroduced(initialIdentityState(names))).toBe(false);
  });
});
