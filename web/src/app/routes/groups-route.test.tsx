import { act, fireEvent, render, screen } from '@testing-library/react';
import { PROTOCOL_VERSION } from '@/config/environment';
import { identityStore } from '@/lib/presence/presence-service';
import { GroupsRoute } from './groups-route';

class Socket {
  static OPEN = 1;
  static current: Socket;
  readyState = Socket.OPEN;
  sent: unknown[] = [];
  onmessage?: (event: { data: string }) => void;
  onclose?: () => void;
  constructor(readonly url: string) { Socket.current = this; }
  close() { this.onclose?.(); }
  send(text: string) { this.sent.push(JSON.parse(text)); }
  receive(frame: unknown) {
    act(() => this.onmessage?.({ data: JSON.stringify(frame) }));
  }
}

const identity = {
  status: 'ready' as const, friendCode: 'clr-AAAA-BBBB', publicKeyBase64: 'cHVibGlj',
  displayName: 'Me', deviceLabel: 'Browser', createdAt: 1,
};
const challenge = { type: 'presence:challenge', protocolVersion: PROTOCOL_VERSION, nonce: 'nonce' };
const ready = { type: 'presence:ready', protocolVersion: PROTOCOL_VERSION, code: identity.friendCode };
const group = {
  id: 'g', name: 'Friends', channels: [], bans: [], invites: [],
  members: [{ code: identity.friendCode, role: 'owner' }],
};

describe('Groups route', () => {
  beforeEach(() => {
    vi.stubGlobal('WebSocket', Socket);
    vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
    vi.spyOn(identityStore, 'sign').mockResolvedValue(new Uint8Array([1]));
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('authenticates the device, creates a group, and hides controls after losing membership', async () => {
    render(<GroupsRoute />);
    const socket = Socket.current;
    expect(socket.url).toContain('/api/v1/groups');
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    expect(identityStore.sign).toHaveBeenCalledWith(new TextEncoder().encode(
      'clarity-identity:v1:groups:' + location.host + ':nonce',
    ));
    expect(socket.sent[0]).toMatchObject({ type: 'presence:hello', publicKey: identity.publicKeyBase64, signature: 'AQ==' });
    socket.receive(ready);
    expect(socket.sent[1]).toEqual({ requestId: 1, command: { type: 'list' } });
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    fireEvent.change(screen.getByLabelText('Group name'), { target: { value: 'Friends' } });
    fireEvent.click(screen.getByText('Create group'));
    expect(socket.sent[2]).toEqual({ requestId: 2, command: { type: 'create', name: 'Friends' } });
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'snapshot', groups: [group] } } });
    fireEvent.click(screen.getByText('Create invitation'));
    expect(socket.sent[3]).toEqual({ requestId: 3, command: { type: 'createInvite', groupId: 'g', ttlSeconds: 86400 } });
    socket.receive({ requestId: 3, result: { type: 'ok', reply: { type: 'inviteCreated', groups: [group], token: 'secret', inviteId: 'aabbccdd' } } });
    expect(screen.getByDisplayValue('secret')).toBeVisible();
    fireEvent.click(screen.getByText('Refresh'));
    socket.receive({ requestId: 4, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    expect(screen.queryByDisplayValue('secret')).toBeNull();
    expect(screen.queryByText('Create invitation')).toBeNull();
  });

  it('drops retired signatures and rejects malformed snapshots', async () => {
    render(<GroupsRoute />);
    const retired = Socket.current;
    retired.receive(challenge);
    act(() => retired.close());
    fireEvent.click(screen.getByText('Reconnect'));
    const current = Socket.current;
    current.receive(challenge);
    await screen.findByText(/Connecting/);
    expect(retired.sent).toHaveLength(0);
    current.receive(ready);
    current.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'snapshot', groups: [{}] } } });
    expect(screen.getByRole('alert')).toHaveTextContent('Could not connect');
  });
});
