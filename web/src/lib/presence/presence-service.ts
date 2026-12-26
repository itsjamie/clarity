// App-wide presence wiring. One IdentityStore, one ContactsStore, and one
// PresenceClient serve the whole tab: the shell, the presenter console, and
// the viewer all observe the same stores. The client is created lazily once
// the identity is ready, and `presenceStore` lets components subscribe before
// that happens.

import { presenceUrl } from '@/config/environment';
import { ContactsStore } from '@/lib/identity/contacts-store';
import { DismissedRequestsStore } from '@/lib/identity/dismissed-requests';
import { IdentityStore } from '@/lib/identity/identity-store';
import { shareableName } from '@/lib/identity/profile-name';
import type { ExternalStateStore } from '@/hooks/use-session-state';
import {
  PresenceClient,
  type HostingAnnouncement,
  type PresenceState,
} from './presence-client';

export const identityStore = new IdentityStore();
export const contactsStore = new ContactsStore();
export const dismissedRequestsStore = new DismissedRequestsStore();

const IDLE_PRESENCE: PresenceState = {
  status: 'idle',
  selfCode: null,
  friends: [],
  requests: [],
};

let client: PresenceClient | null = null;
let clientKey: string | null = null;
let started = false;
let pendingAnnouncement: HostingAnnouncement | null = null;
const listeners = new Set<() => void>();

/** A stable store over the lazily-created presence client. */
export const presenceStore: ExternalStateStore<PresenceState> = {
  subscribe(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  getSnapshot() {
    return client?.getSnapshot() ?? IDLE_PRESENCE;
  },
};

/**
 * Loads the identity and, once it is ready, connects the presence socket,
 * keeps the contact subscription and the name that friends see current, and
 * takes over what the server tells about contacts. Idempotent; call from any
 * route that needs presence.
 */
export function ensurePresenceStarted(): void {
  if (started) return;
  started = true;
  contactsStore.subscribe(tellContacts);
  // Invites are meant to be answered in the moment: sweep aged-out pending
  // contacts on start and periodically. The store subscription above then
  // shrinks the presence subscription, withdrawing the request server-side.
  contactsStore.expireInvites();
  window.setInterval(() => contactsStore.expireInvites(), 30_000);
  void identityStore.load().then(() => {
    followIdentity();
    identityStore.subscribe(followIdentity);
  });
}

/** Announces the hosted room (or `null` when hosting ends) to friends. */
export function announceHosting(hosting: HostingAnnouncement | null): void {
  pendingAnnouncement = hosting;
  client?.announce(hosting);
}

function followIdentity(): void {
  const identity = identityStore.getSnapshot();
  if (identity.status !== 'ready') return;
  if (clientKey !== identity.publicKeyBase64) connectAs(identity.publicKeyBase64);
  client?.setName(shareableName(identity.displayName ?? ''));
}

function connectAs(publicKeyBase64: string): void {
  client?.disconnect();
  clientKey = publicKeyBase64;
  client = new PresenceClient({
    url: presenceUrl(),
    identity: {
      publicKeyBase64,
      sign: (message) => identityStore.sign(message),
    },
  });
  client.subscribe(() => {
    tellContacts();
    learnContacts();
    listeners.forEach((listener) => listener());
  });
  tellContacts();
  if (pendingAnnouncement) client.announce(pendingAnnouncement);
  client.connect();
  listeners.forEach((listener) => listener());
}

/** Tells the server who your contacts are. Without a connection that waits for
 * the next one, and so does the request to a new contact. */
function tellContacts(): void {
  client?.setContacts(contactsStore.getSnapshot().contacts.map((contact) => contact.code));
  if (client?.getSnapshot().status === 'ready') contactsStore.markSent();
}

/**
 * Takes over what the server tells about contacts. It only reveals a friend
 * once both sides added each other, so seeing one is the answer that a request
 * waits for. The desktop does the same in `presence::learn`.
 */
function learnContacts(): void {
  const friends = client?.getSnapshot().friends ?? [];
  for (const { code, name } of friends) {
    contactsStore.confirm(code);
    // Somebody with an older app has none to tell.
    if (name !== undefined) contactsStore.learnName(code, name);
  }
}
