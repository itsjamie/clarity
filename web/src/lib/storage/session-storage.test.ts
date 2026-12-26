import { forgetLinkCode, keepLinkCode, loadPresenterCredentials, storageKeys, storePresenterCredentials, sweepPresenterCredentials, takeInviteSecret, takeLinkCode } from './session-storage';

describe('presenter credential expiry', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
    sessionStorage.clear();
  });
  it('keeps cross-tab rejoin until expiry and sweeps credentials after a closed tab', () => {
    const clock = vi.spyOn(Date, 'now').mockReturnValue(1000);
    const credentials = { presenterSecret: 'secret', viewerUrl: 'invite' };
    storePresenterCredentials('one', credentials, 60);
    storePresenterCredentials('two', credentials, 120);
    sessionStorage.clear();
    expect(loadPresenterCredentials('one')).toEqual(credentials);
    clock.mockReturnValue(61000);
    sweepPresenterCredentials();
    expect(loadPresenterCredentials('one')).toBeNull();
    expect(localStorage.getItem(storageKeys.viewerUrl('one'))).toBeNull();
    expect(loadPresenterCredentials('two')).toEqual(credentials);
    clock.mockReturnValue(121000);
    expect(loadPresenterCredentials('two')).toBeNull();
  });
});

describe('viewer invitation storage', () => {
  it('extracts the fragment, stores it in session storage, and removes it from the address bar', () => {
    const values = new Map<string, string>();
    const replaceState = vi.fn();
    const secret = takeInviteSecret(
      'room',
      { hash: '#s3cret', pathname: '/r/room', search: '' },
      {
        getItem: (key) => values.get(key) ?? null,
        setItem: (key, value) => values.set(key, value),
      },
      { replaceState },
    );
    expect(secret).toBe('s3cret');
    expect(values.get(storageKeys.viewerSecret('room'))).toBe('s3cret');
    expect(replaceState).toHaveBeenCalledWith(null, '', '/r/room');
  });

  it('recovers the secret from session storage when no fragment is present', () => {
    const key = storageKeys.viewerSecret('room');
    const secret = takeInviteSecret(
      'room',
      { hash: '', pathname: '/r/room', search: '' },
      { getItem: (candidate) => (candidate === key ? 'stored' : null), setItem: vi.fn() },
      { replaceState: vi.fn() },
    );
    expect(secret).toBe('stored');
  });
});

describe('the code of a link into a group or for a device', () => {
  const group = '0123456789ab4def8123456789abcdef';
  const open = (address: string) => window.history.replaceState({ key: 'visit' }, '', address);
  afterEach(() => {
    sessionStorage.clear();
    localStorage.clear();
    open('/');
  });

  it('leaves the address bar at once and stays with the tab until it is used', () => {
    open('/join#' + group);
    expect(takeLinkCode('group')).toBe(group);
    expect(window.location.href).toBe(window.location.origin + '/join');
    // The router keeps its own notes there.
    expect(window.history.state).toEqual({ key: 'visit' });
    expect(takeLinkCode('group')).toBe(group);
    expect(takeLinkCode('device')).toBeNull();
    expect(localStorage).toHaveLength(0);
    forgetLinkCode('group');
    expect(takeLinkCode('group')).toBeNull();
  });

  it('is found behind what other apps put into an address', () => {
    open('/join?fbclid=abc#' + group.toUpperCase());
    expect(takeLinkCode('group')).toBe(group);
    expect(window.location.href).toBe(window.location.origin + '/join');
    open('/link/#k7qm4-rtx9p');
    expect(takeLinkCode('device')).toBe('K7QM4RTX9P');
  });

  it('is never an older one when the address holds something else', () => {
    for (const broken of ['/join#' + group.slice(1), '/join#K7QM4RTX9P', '/join#%20']) {
      keepLinkCode({ kind: 'group', code: group });
      open(broken);
      expect(takeLinkCode('group')).toBeNull();
      expect(window.location.hash).toBe('');
      expect(sessionStorage).toHaveLength(0);
    }
  });

  it('can be handed over without an address', () => {
    keepLinkCode({ kind: 'device', code: 'K7QM4RTX9P' });
    open('/link');
    expect(takeLinkCode('device')).toBe('K7QM4RTX9P');
  });
});
