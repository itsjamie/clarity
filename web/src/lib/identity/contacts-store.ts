// The local contact list: friends added by code, mirroring
// `clarity_identity::contacts`. Presence is not modeled here — a contact stays
// unconfirmed until the friend shows up on the presence socket.

import type { ExternalStateStore } from '@/hooks/use-session-state';
import { browserStorage } from '@/lib/storage/browser-storage';
import { onOtherTab } from '@/lib/storage/other-tabs';
import { normalizeFriendCode } from './friend-code';

export interface Contact {
  /** Canonical friend code (`clr-XXXX-XXXX`). */
  code: string;
  /** The local, private label for this friend. Empty when they were added
   * without a nickname, so read it through `contactName`. */
  name: string;
  /** What they call themselves, as the server last told. Saved, so that they
   * have a name while they are away. */
  sharedName?: string;
  addedAt: number;
  /** False until the friend is first seen online; presence sets it. */
  confirmed: boolean;
  /** Your request still waits for a connection. Never set once it went out. */
  unsent?: true;
  /** Leads the lists on this device. */
  pinned?: boolean;
}

export interface ContactsState {
  contacts: readonly Contact[];
}

/** Your own name for someone. Undefined if they are not a contact, or if the
 * name is blank or only repeats their code. */
export function contactName(contacts: readonly Contact[], code: string): string | undefined {
  const name = contacts.find((contact) => contact.code === code)?.name.trim();
  return name && normalizeFriendCode(name) !== code ? name : undefined;
}

/** What a friend calls themselves. Undefined if they are not a contact, or if
 * they chose no name. */
export function friendName(contacts: readonly Contact[], code: string): string | undefined {
  return contacts.find((contact) => contact.code === code)?.sharedName?.trim() || undefined;
}

const CONTACTS_KEY = 'clarity:contacts';

/**
 * How long an unaccepted invite lives. Adding a friend is something both
 * people do in the moment; a contact the other side has not accepted within
 * this window is dropped rather than left waiting forever. Mirrors the
 * server's request TTL, so the invite disappears for both sides on roughly
 * the same clock.
 */
export const INVITE_TTL_MS = 10 * 60 * 1000;

export class ContactsStore implements ExternalStateStore<ContactsState> {
  readonly #listeners = new Set<() => void>();
  readonly #storage: Pick<Storage, 'getItem' | 'setItem'>;
  #state: ContactsState;

  public constructor(storage: Pick<Storage, 'getItem' | 'setItem'> = browserStorage('localStorage')) {
    this.#storage = storage;
    this.#state = { contacts: loadContacts(storage) };
    onOtherTab(storage, CONTACTS_KEY, () => this.#adopt(loadContacts(storage)));
  }

  public getSnapshot = (): ContactsState => this.#state;

  public subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /**
   * Adds a friend by code. The code is normalized first; `ownCode` is rejected
   * so a user cannot add themselves. New contacts start unconfirmed, with a
   * request that still has to go out.
   */
  public add(code: string, name: string, ownCode: string | null): Contact {
    const normalized = normalizeFriendCode(code);
    if (!normalized) throw new Error('That isn’t a friend code. It looks like clr-ABCD-EFGH.');
    if (normalized === ownCode) throw new Error('That’s your own code. Enter your friend’s.');
    if (this.#state.contacts.some((contact) => contact.code === normalized)) {
      throw new Error('You already added this person.');
    }
    const contact: Contact = {
      code: normalized,
      name: name.trim(),
      addedAt: Date.now(),
      confirmed: false,
      unsent: true,
    };
    this.#replace([...this.#state.contacts, contact]);
    return contact;
  }

  public remove(code: string): void {
    this.#replace(this.#state.contacts.filter((contact) => contact.code !== code));
  }

  /** The server knows the whole list now, and with it every request. */
  public markSent(): void {
    this.#state.contacts.forEach(({ code }) => this.#change(code, { unsent: undefined }));
  }

  /** Marks a contact as confirmed (seen online at least once). */
  public confirm(code: string): void {
    this.#change(code, { confirmed: true, unsent: undefined });
  }

  /** Remembers what a friend calls themselves. An empty name is none. */
  public learnName(code: string, name: string): void {
    this.#change(code, { sharedName: name.trim() || undefined });
  }

  /** Changes your own name for a friend. An empty one leaves theirs. */
  public rename(code: string, name: string): void {
    this.#change(code, { name: name.trim() });
  }

  /** Puts a friend ahead of the others in the lists, or back among them. */
  public pin(code: string, pinned: boolean): void {
    this.#change(code, { pinned });
  }

  /**
   * Drops unconfirmed contacts whose invite has aged out ([`INVITE_TTL_MS`]);
   * `true` when any were dropped. Removing the contact shrinks the presence
   * subscription, which withdraws the request server-side.
   */
  public expireInvites(now: number = Date.now()): boolean {
    const kept = this.#state.contacts.filter(
      (contact) => contact.confirmed || now - contact.addedAt < INVITE_TTL_MS,
    );
    if (kept.length === this.#state.contacts.length) return false;
    this.#replace(kept);
    return true;
  }

  /** Tells nobody when it changes nothing, such as for someone who is no contact. */
  #change(code: string, change: Partial<Omit<Contact, 'code'>>): void {
    const contact = this.#state.contacts.find((item) => item.code === code);
    if (!contact || (Object.keys(change) as (keyof typeof change)[]).every((key) => contact[key] === change[key])) return;
    this.#replace(this.#state.contacts.map((item) => (item === contact ? { ...item, ...change } : item)));
  }

  #replace(contacts: Contact[]): void {
    this.#storage.setItem(CONTACTS_KEY, JSON.stringify(contacts));
    this.#adopt(contacts);
  }

  #adopt(contacts: Contact[]): void {
    this.#state = { contacts };
    this.#listeners.forEach((listener) => listener());
  }
}

function loadContacts(storage: Pick<Storage, 'getItem'>): Contact[] {
  try {
    const raw = storage.getItem(CONTACTS_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(isContact);
  } catch {
    return [];
  }
}

function isContact(value: unknown): value is Contact {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as Contact).code === 'string' &&
    typeof (value as Contact).name === 'string' &&
    typeof (value as Contact).addedAt === 'number' &&
    typeof (value as Contact).confirmed === 'boolean'
  );
}
