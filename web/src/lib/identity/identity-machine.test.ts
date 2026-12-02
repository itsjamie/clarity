import {
  identityTransition,
  initialIdentityState,
  type IdentityEvent,
  type IdentityState,
} from './identity-machine';

const names = { displayName: 'Jamie', deviceLabel: 'Laptop' };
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
});
