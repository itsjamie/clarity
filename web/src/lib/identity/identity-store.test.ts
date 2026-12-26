import { webcrypto } from 'node:crypto';

import {
  IdentityStore,
  type IdentityKeyStorage,
  type StoredIdentityKeys,
} from './identity-store';

const subtle = webcrypto.subtle as SubtleCrypto;

describe('identity store', () => {
  it('creates a ready identity with a friend code and signing key', async () => {
    const store = new IdentityStore({ keys: memoryKeys(), storage: memoryStorage(), subtle });
    await store.load();
    expect(store.getSnapshot().status).toBe('absent');

    await store.create('Jamie', 'Test device');
    const state = store.getSnapshot();
    expect(state.status).toBe('ready');
    expect(state.displayName).toBe('Jamie');
    expect(state.deviceLabel).toBe('Test device');
    expect(state.friendCode).toMatch(/^clr-[A-Z2-7]{4}-[A-Z2-7]{4}$/);
    expect(atob(state.publicKeyBase64!)).toHaveLength(32);

    const signature = await store.sign(new TextEncoder().encode('challenge-nonce'));
    expect(signature).toHaveLength(64);
  });

  it('restores a persisted identity on load', async () => {
    const keys = memoryKeys();
    const storage = memoryStorage();
    const first = new IdentityStore({ keys, storage, subtle });
    await first.create('Jamie');
    const code = first.getSnapshot().friendCode;

    const second = new IdentityStore({ keys, storage, subtle });
    await second.load();
    expect(second.getSnapshot().status).toBe('ready');
    expect(second.getSnapshot().friendCode).toBe(code);
    expect(second.getSnapshot().displayName).toBe('Jamie');
  });

  it('keeps the identity that another tab made since this one looked', async () => {
    const keys = memoryKeys();
    const storage = memoryStorage();
    const tabs = [1, 2, 3].map(() => new IdentityStore({ keys, storage, subtle }));
    const [first, second, third] = tabs as [IdentityStore, IdentityStore, IdentityStore];
    await Promise.all(tabs.map((tab) => tab.load()));
    expect(tabs.map((tab) => tab.getSnapshot().status)).toEqual(['absent', 'absent', 'absent']);

    await first.create('Nora');
    const { friendCode } = first.getSnapshot();
    // Linking a device makes an identity without a name, and takes none away.
    await second.create();
    expect(second.getSnapshot()).toMatchObject({ status: 'ready', friendCode, displayName: 'Nora' });
    await third.create('Nora B.');
    expect(third.getSnapshot()).toMatchObject({ status: 'ready', friendCode, displayName: 'Nora B.' });

    const later = new IdentityStore({ keys, storage, subtle });
    await later.load();
    expect(later.getSnapshot()).toMatchObject({ friendCode, displayName: 'Nora B.' });
  });

  it('forgets the name of an identity that is gone', async () => {
    const storage = memoryStorage();
    storage.setItem('clarity:identity:display-name', 'Nora');
    const store = new IdentityStore({ keys: memoryKeys(), storage, subtle });
    await store.create();
    expect(store.getSnapshot()).toMatchObject({ status: 'ready', displayName: null });
    // So the next page still knows that nobody was asked for one.
    expect(new IdentityStore({ keys: memoryKeys(), storage, subtle }).getSnapshot().displayName).toBeNull();
    store.setDisplayName('');
    expect(new IdentityStore({ keys: memoryKeys(), storage, subtle }).getSnapshot().displayName).toBe('');
  });

  it('rotates to a new friend code while keeping the names', async () => {
    const store = new IdentityStore({ keys: memoryKeys(), storage: memoryStorage(), subtle });
    await store.create('Jamie', 'Studio');
    const before = store.getSnapshot().friendCode;
    await store.rotate();
    const after = store.getSnapshot();
    expect(after.friendCode).not.toBe(before);
    expect(after.displayName).toBe('Jamie');
    expect(after.deviceLabel).toBe('Studio');
  });

  it('keeps a new friend code for the next visit', async () => {
    const keys = memoryKeys();
    const storage = memoryStorage();
    const store = new IdentityStore({ keys, storage, subtle });
    await store.create('Jamie');
    await store.rotate();
    const { friendCode } = store.getSnapshot();
    const later = new IdentityStore({ keys, storage, subtle });
    await later.load();
    // Someone who shook off an old code must not get it back.
    expect(later.getSnapshot()).toMatchObject({ friendCode, displayName: 'Jamie' });
  });

  it('reports unsupported when Ed25519 keys cannot be generated', async () => {
    const noEd25519 = {
      generateKey: () => Promise.reject(new Error('unsupported algorithm')),
    } as unknown as SubtleCrypto;
    const store = new IdentityStore({
      keys: memoryKeys(),
      storage: memoryStorage(),
      subtle: noEd25519,
    });
    await store.load();
    expect(store.getSnapshot().status).toBe('unsupported');
    await expect(store.create('Jamie')).rejects.toThrow();
    expect(store.getSnapshot().status).toBe('unsupported');
  });

  it('knows before anybody types a name that a browser would not keep it', async () => {
    const blocked = () => Promise.reject(new DOMException('Access is denied for this document.', 'SecurityError'));
    const store = new IdentityStore({ keys: { load: blocked, add: blocked, save: blocked }, storage: memoryStorage(), subtle });
    await store.load();
    expect(store.getSnapshot().status).toBe('unsupported');
  });

  it('keeps the current identity ready when a rotation fails', async () => {
    let failGeneration = false;
    const flaky = {
      generateKey: (...args: Parameters<SubtleCrypto['generateKey']>) =>
        failGeneration ? Promise.reject(new Error('unavailable')) : subtle.generateKey(...args),
      exportKey: subtle.exportKey.bind(subtle),
      sign: subtle.sign.bind(subtle),
      digest: subtle.digest.bind(subtle),
    } as unknown as SubtleCrypto;
    const store = new IdentityStore({ keys: memoryKeys(), storage: memoryStorage(), subtle: flaky });
    await store.create('Jamie');
    const before = store.getSnapshot();

    failGeneration = true;
    await expect(store.rotate()).rejects.toThrow('Ed25519');

    expect(store.getSnapshot()).toBe(before);
    expect(store.getSnapshot().status).toBe('ready');
    expect(await store.sign(new TextEncoder().encode('still signs'))).toHaveLength(64);
  });

  it('persists edited names', () => {
    const storage = memoryStorage();
    const store = new IdentityStore({ keys: memoryKeys(), storage, subtle });
    store.setDisplayName('  Mara  ');
    store.setDeviceLabel('Laptop');
    expect(storage.getItem('clarity:identity:display-name')).toBe('Mara');
    expect(storage.getItem('clarity:identity:device-label')).toBe('Laptop');
  });

  describe('who sees the name', () => {
    const key = 'clarity:identity:display-name';
    const open = (storage: ReturnType<typeof memoryStorage>, keys = memoryKeys()) => new IdentityStore({ keys, storage, subtle });
    const before = (name: string) => {
      const storage = memoryStorage();
      storage.setItem(key, name);
      return storage;
    };

    it('needs no word after a first run, which says it beside the field', async () => {
      const storage = memoryStorage(), keys = memoryKeys();
      await open(storage, keys).create('Jamie');
      expect(open(storage, keys).getSnapshot()).toMatchObject({ displayName: 'Jamie', nameExplained: true });
    });

    it.each([
      ['a confirmation', (store: IdentityStore) => { store.explainName(); }, 'Jamie'],
      ['a new name', (store: IdentityStore) => { store.setDisplayName('Mara'); }, 'Mara'],
    ])('is news to a profile from before until %s, and never again', (_, answer, name) => {
      const storage = before('Jamie');
      const store = open(storage);
      expect(store.getSnapshot().nameExplained).toBe(false);
      answer(store);
      expect(store.getSnapshot().nameExplained).toBe(true);
      expect(open(storage).getSnapshot()).toMatchObject({ displayName: name, nameExplained: true });
    });

    it('is still news after the key was replaced', async () => {
      const store = open(before('Jamie'));
      await store.rotate();
      expect(store.getSnapshot()).toMatchObject({ status: 'ready', displayName: 'Jamie', nameExplained: false });
    });

    it('takes the word for an empty name as no name, unless somebody chose it', () => {
      const storage = before('Anonymous');
      const store = open(storage);
      expect(store.getSnapshot().displayName).toBe('');
      store.setDisplayName('Anonymous');
      expect(open(storage).getSnapshot().displayName).toBe('Anonymous');
    });

    it('rests for this visit where the storage is full, and leaves everything as it was', () => {
      const storage = before('Jamie');
      const full = { ...storage, setItem: () => { throw new DOMException('Full', 'QuotaExceededError'); } };
      const store = open(full);
      store.explainName();
      expect(store.getSnapshot()).toMatchObject({ displayName: 'Jamie', nameExplained: true });
      expect(() => { store.setDisplayName('Mara'); }).toThrow();
      expect(store.getSnapshot().displayName).toBe('Jamie');
      expect(open(full).getSnapshot()).toMatchObject({ displayName: 'Jamie', nameExplained: false });
    });
  });

  it.each(['names', 'keys'])('leaves no half of a profile where the browser cannot save the %s', async (part) => {
    const keys = memoryKeys(), storage = memoryStorage();
    const refuse = () => { throw new DOMException('Failed to execute setItem', 'QuotaExceededError'); };
    const store = new IdentityStore({
      keys: part === 'keys' ? { ...keys, add: () => Promise.resolve().then(refuse) } : keys,
      storage: part === 'names' ? { ...storage, setItem: refuse } : storage, subtle,
    });
    await store.load();
    await expect(store.create('Jamie')).rejects.toThrow('Failed to execute setItem');
    expect(store.getSnapshot().status).toBe('absent');
    expect(await keys.load()).toBeNull();
  });

  it('follows a name changed in another tab', () => {
    const storage = window.localStorage;
    const store = new IdentityStore({ keys: memoryKeys(), storage, subtle });
    const changed = vi.fn();
    store.subscribe(changed);
    const elsewhere = (key: string | null, newValue: string | null, storageArea = storage) =>
      window.dispatchEvent(new StorageEvent('storage', { key, newValue, storageArea }));
    elsewhere('clarity:identity:display-name', 'Mara');
    elsewhere('clarity:identity:device-label', 'Laptop');
    expect(store.getSnapshot()).toMatchObject({ displayName: 'Mara', deviceLabel: 'Laptop', nameExplained: false });
    expect(changed).toHaveBeenCalledTimes(2);
    elsewhere('clarity:identity:display-name', 'Zed', window.sessionStorage);
    elsewhere('clarity:settings', 'Zed');
    elsewhere(null, null);
    expect(changed).toHaveBeenCalledTimes(2);
    // Somebody read there who sees the name.
    elsewhere('clarity:identity:name-explained', 'yes');
    expect(store.getSnapshot().nameExplained).toBe(true);
  });
});

function memoryKeys(): IdentityKeyStorage {
  let stored: StoredIdentityKeys | null = null;
  return {
    load: () => Promise.resolve(stored),
    add: (keys) => {
      stored ??= keys;
      return Promise.resolve(stored);
    },
    save: (keys) => {
      stored = keys;
      return Promise.resolve();
    },
  };
}

function memoryStorage(): Pick<Storage, 'getItem' | 'setItem' | 'removeItem'> {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
    removeItem: (key) => values.delete(key),
  };
}
