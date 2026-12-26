import { contactName, ContactsStore, friendName, INVITE_TTL_MS } from './contacts-store';

describe('contacts store', () => {
  it('normalizes codes and starts contacts unconfirmed', () => {
    const store = new ContactsStore(memoryStorage());
    const contact = store.add('  joyg 7dso ', ' Mara ', 'clr-AAAA-AAAA');
    expect(contact.code).toBe('clr-JOYG-7DSO');
    expect(contact.name).toBe('Mara');
    expect(contact.confirmed).toBe(false);
    expect(contactName(store.getSnapshot().contacts, 'clr-JOYG-7DSO')).toBe('Mara');
  });

  it('has no name for a contact without a nickname', () => {
    const store = new ContactsStore(memoryStorage());
    store.add('clr-JOYG-7DSO', '', null);
    store.add('clr-RQGM-C6QE', 'rqgm c6qe', null);
    const { contacts } = store.getSnapshot();
    expect(contactName(contacts, 'clr-JOYG-7DSO')).toBeUndefined();
    expect(contactName(contacts, 'clr-RQGM-C6QE')).toBeUndefined();
    expect(contactName(contacts, 'clr-AAAA-AAAA')).toBeUndefined();
  });

  it('rejects invalid codes, the own code, and duplicates', () => {
    const store = new ContactsStore(memoryStorage());
    expect(() => store.add('clr-abc', 'X', null)).toThrow('That isn’t a friend code.');
    expect(() => store.add('clr-JOYG-7DSO', 'Me', 'clr-JOYG-7DSO')).toThrow('your own code');
    store.add('clr-JOYG-7DSO', 'Mara', null);
    expect(() => store.add('joyg7dso', 'Again', null)).toThrow('already added');
  });

  it('renames and pins a friend, and keeps both after a reload', () => {
    const storage = memoryStorage();
    const store = new ContactsStore(storage);
    store.add('clr-JOYG-7DSO', 'Mara', null);
    const listener = vi.fn();
    store.subscribe(listener);
    store.rename('clr-JOYG-7DSO', ' Mara from work ');
    store.pin('clr-JOYG-7DSO', true);
    expect(new ContactsStore(storage).getSnapshot().contacts).toMatchObject([{ name: 'Mara from work', pinned: true }]);
    store.rename('clr-JOYG-7DSO', '');
    expect(contactName(store.getSnapshot().contacts, 'clr-JOYG-7DSO')).toBeUndefined();
    store.pin('clr-JOYG-7DSO', false);
    expect(listener).toHaveBeenCalledTimes(4);
    // Nothing to tell when nothing changed, or for someone who is no contact.
    store.pin('clr-JOYG-7DSO', false);
    store.rename('clr-RQGM-C6QE', 'Dan');
    expect(listener).toHaveBeenCalledTimes(4);
    expect(store.getSnapshot().contacts).toHaveLength(1);
  });

  it('keeps what a friend calls themselves beside your name for them', () => {
    const storage = memoryStorage();
    const store = new ContactsStore(storage);
    store.add('clr-JOYG-7DSO', 'Mara', null);
    const listener = vi.fn();
    store.subscribe(listener);
    const known = () => friendName(store.getSnapshot().contacts, 'clr-JOYG-7DSO');
    store.learnName('clr-JOYG-7DSO', '');
    expect(known()).toBeUndefined();
    expect(listener).not.toHaveBeenCalled();
    store.learnName('clr-JOYG-7DSO', 'Captain');
    store.learnName('clr-JOYG-7DSO', 'Captain');
    store.learnName('clr-RQGM-C6QE', 'Nobody');
    expect(listener).toHaveBeenCalledTimes(1);
    const { contacts } = new ContactsStore(storage).getSnapshot();
    expect(friendName(contacts, 'clr-JOYG-7DSO')).toBe('Captain');
    expect(friendName(contacts, 'clr-RQGM-C6QE')).toBeUndefined();
    expect(contactName(contacts, 'clr-JOYG-7DSO')).toBe('Mara');
    // They took their name back.
    store.learnName('clr-JOYG-7DSO', '');
    expect(known()).toBeUndefined();
    expect(storage.getItem('clarity:contacts')).not.toContain('shared');
  });

  it('confirms, removes, and persists across reloads', () => {
    const storage = memoryStorage();
    const store = new ContactsStore(storage);
    store.add('clr-JOYG-7DSO', 'Mara', null);
    store.add('clr-RQGM-C6QE', 'Dan', null);
    store.confirm('clr-JOYG-7DSO');
    store.remove('clr-RQGM-C6QE');

    const reloaded = new ContactsStore(storage);
    expect(reloaded.getSnapshot().contacts).toHaveLength(1);
    expect(reloaded.getSnapshot().contacts[0]).toMatchObject({
      code: 'clr-JOYG-7DSO',
      name: 'Mara',
      confirmed: true,
    });
  });

  it('remembers which requests still have to go out', () => {
    const storage = memoryStorage();
    const store = new ContactsStore(storage);
    const listener = vi.fn();
    store.subscribe(listener);
    const unsent = () => new ContactsStore(storage).getSnapshot().contacts.filter((contact) => contact.unsent).map(({ name }) => name);
    store.add('clr-JOYG-7DSO', 'Mara', null);
    expect(unsent()).toEqual(['Mara']);
    store.markSent();
    expect(unsent()).toEqual([]);
    store.add('clr-RQGM-C6QE', 'Dan', null);
    expect(unsent()).toEqual(['Dan']);
    // Whoever answered must have got it.
    store.confirm('clr-RQGM-C6QE');
    expect(unsent()).toEqual([]);
    expect(listener).toHaveBeenCalledTimes(4);
    store.markSent();
    expect(listener).toHaveBeenCalledTimes(4);
  });

  it('keeps the friends that another tab added, and tells about them', () => {
    const storage = window.localStorage;
    onTestFinished(() => storage.clear());
    const [here, elsewhere] = [new ContactsStore(storage), new ContactsStore(storage)];
    const told = (key: string, storageArea = storage) => window.dispatchEvent(new StorageEvent('storage', { key, storageArea }));
    here.add('clr-JOYG-7DSO', 'Mara', null);
    told('clarity:contacts');
    elsewhere.add('clr-RQGM-C6QE', 'Dan', null);
    const listener = vi.fn();
    here.subscribe(listener);
    told('clarity:contacts');
    expect(here.getSnapshot().contacts.map(({ name }) => name)).toEqual(['Mara', 'Dan']);
    told('clarity:settings');
    told('clarity:contacts', window.sessionStorage);
    expect(listener).toHaveBeenCalledTimes(1);
    here.confirm('clr-JOYG-7DSO');
    expect(new ContactsStore(storage).getSnapshot().contacts.map(({ name, confirmed }) => [name, confirmed])).toEqual([['Mara', true], ['Dan', false]]);
  });

  it('notifies subscribers and keeps snapshots immutable per change', () => {
    const store = new ContactsStore(memoryStorage());
    const listener = vi.fn();
    store.subscribe(listener);
    const before = store.getSnapshot();
    store.add('clr-JOYG-7DSO', 'Mara', null);
    expect(listener).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot()).not.toBe(before);
  });

  it('ignores corrupt persisted state', () => {
    const storage = memoryStorage();
    storage.setItem('clarity:contacts', '{nonsense');
    expect(new ContactsStore(storage).getSnapshot().contacts).toEqual([]);
  });

  it('expires an unaccepted invite after its TTL, keeping friends and fresh invites', () => {
    const store = new ContactsStore(memoryStorage());
    const added = store.add('clr-JOYG-7DSO', 'Mara', null).addedAt;
    store.add('clr-A5X2-Q4ZI', 'Rob', null);
    store.confirm('clr-A5X2-Q4ZI');

    // Just inside the window nothing changes; just past it the unaccepted
    // invite is dropped while the confirmed friend stays, however old.
    expect(store.expireInvites(added + INVITE_TTL_MS - 1)).toBe(false);
    expect(store.expireInvites(added + INVITE_TTL_MS)).toBe(true);
    expect(store.getSnapshot().contacts.map((contact) => contact.code)).toEqual([
      'clr-A5X2-Q4ZI',
    ]);
    expect(store.expireInvites(added + INVITE_TTL_MS)).toBe(false);
  });

  it('notifies subscribers when an invite expires', () => {
    const store = new ContactsStore(memoryStorage());
    const added = store.add('clr-JOYG-7DSO', 'Mara', null).addedAt;
    const listener = vi.fn();
    store.subscribe(listener);
    store.expireInvites(added + INVITE_TTL_MS);
    expect(listener).toHaveBeenCalledTimes(1);
  });
});

function memoryStorage(): Pick<Storage, 'getItem' | 'setItem'> {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
  };
}
