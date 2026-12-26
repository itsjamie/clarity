interface IdentityNames {
  /** Friends and people in your groups see it. Empty is a choice. Null means
   * that nobody was asked: linking this browser makes an identity before it
   * knows the name, and linking can fail. */
  displayName: string | null;
  deviceLabel: string;
  /** This person knows who sees the name. It stayed on the device until an update changed that, so a
   * profile from before needs to hear it once. */
  nameExplained: boolean;
}

/**
 * The browser-local identity. The names exist in every state; the key fields
 * exist only in `ready`, so narrowing on `status` is the only check a
 * consumer needs.
 *
 *   loading ──adopted──▶ ready
 *   loading ──missing──▶ absent (this browser can make and keep one) | unsupported
 *   absent ──adopted──▶ ready
 *   absent | loading ──key-generation-failed──▶ unsupported
 *   ready ──adopted──▶ ready (a rotation's new keys)
 *   ready ──missing | key-generation-failed──▶ ready (the loaded keys still sign)
 *   any ──renamed──▶ same status, new names, or the same ones and now explained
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
  /** A load found no usable keys; `supported` says whether new ones can be made and kept. */
  | { type: 'missing'; supported: boolean }
  | { type: 'key-generation-failed' }
  | ({ type: 'renamed' } & Partial<IdentityNames>);

/** Whether someone is at home in this browser. For everybody else there is the first run. */
export const isIntroduced = ({ status, displayName }: Pick<IdentityState, 'status' | 'displayName'>) =>
  status === 'ready' && displayName !== null;

export function initialIdentityState(names: IdentityNames): IdentityState {
  return { status: 'loading', ...names, friendCode: null, publicKeyBase64: null, createdAt: null };
}

/** The pure transition function; returns `state` itself when nothing changes. */
export function identityTransition(state: IdentityState, event: IdentityEvent): IdentityState {
  switch (event.type) {
    case 'adopted':
      return {
        ...state,
        status: 'ready',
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
      const { displayName = state.displayName, deviceLabel = state.deviceLabel, nameExplained = state.nameExplained } = event;
      return displayName === state.displayName && deviceLabel === state.deviceLabel && nameExplained === state.nameExplained
        ? state
        : { ...state, displayName, deviceLabel, nameExplained };
    }
  }
}

function withoutKeys(
  state: IdentityState,
  status: 'unsupported' | 'absent',
): IdentityState {
  if (state.status === status) return state;
  return { ...state, status, friendCode: null, publicKeyBase64: null, createdAt: null };
}
