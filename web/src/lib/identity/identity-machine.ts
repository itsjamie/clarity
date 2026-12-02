interface IdentityNames {
  displayName: string;
  deviceLabel: string;
}

/**
 * The browser-local identity. The names exist in every state; the key fields
 * exist only in `ready`, so narrowing on `status` is the only check a
 * consumer needs.
 *
 *   loading ──adopted──▶ ready
 *   loading ──missing──▶ absent (Ed25519 available) | unsupported
 *   absent ──adopted──▶ ready
 *   absent | loading ──key-generation-failed──▶ unsupported
 *   ready ──adopted──▶ ready (a rotation's new keys)
 *   ready ──missing | key-generation-failed──▶ ready (the loaded keys still sign)
 *   any ──renamed──▶ same status, new names
 */
export type IdentityState =
  | (IdentityNames & {
      status: 'loading' | 'unsupported' | 'absent';
      friendCode: null;
      publicKeyBase64: null;
      createdAt: null;
    })
  | (IdentityNames & {
      status: 'ready';
      friendCode: string;
      publicKeyBase64: string;
      createdAt: number;
    });

export type IdentityStatus = IdentityState['status'];

export type IdentityEvent =
  | { type: 'adopted'; friendCode: string; publicKeyBase64: string; createdAt: number }
  /** A load found no usable keys; `supported` says whether new ones can be made. */
  | { type: 'missing'; supported: boolean }
  | { type: 'key-generation-failed' }
  | { type: 'renamed'; displayName?: string; deviceLabel?: string };

export function initialIdentityState(names: IdentityNames): IdentityState {
  return { status: 'loading', ...names, friendCode: null, publicKeyBase64: null, createdAt: null };
}

/** The pure transition function; returns `state` itself when nothing changes. */
export function identityTransition(state: IdentityState, event: IdentityEvent): IdentityState {
  switch (event.type) {
    case 'adopted':
      return {
        status: 'ready',
        displayName: state.displayName,
        deviceLabel: state.deviceLabel,
        friendCode: event.friendCode,
        publicKeyBase64: event.publicKeyBase64,
        createdAt: event.createdAt,
      };
    case 'missing':
      // A load that finds nothing must not undo an identity created meanwhile.
      if (state.status === 'ready') return state;
      return withoutKeys(state, event.supported ? 'absent' : 'unsupported');
    case 'key-generation-failed':
      // A failed rotation keeps the identity it would have replaced.
      if (state.status === 'ready') return state;
      return withoutKeys(state, 'unsupported');
    case 'renamed': {
      const displayName = event.displayName ?? state.displayName;
      const deviceLabel = event.deviceLabel ?? state.deviceLabel;
      return displayName === state.displayName && deviceLabel === state.deviceLabel
        ? state
        : { ...state, displayName, deviceLabel };
    }
  }
}

function withoutKeys(
  state: IdentityState,
  status: 'unsupported' | 'absent',
): IdentityState {
  if (state.status === status) return state;
  return {
    status,
    displayName: state.displayName,
    deviceLabel: state.deviceLabel,
    friendCode: null,
    publicKeyBase64: null,
    createdAt: null,
  };
}
