import { act, fireEvent, render, screen } from '@testing-library/react';
import { webcrypto } from 'node:crypto';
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
  showPresence: false,
  members: [{ code: identity.friendCode, role: 'owner', blocked: false, online: false }],
};

describe('Groups route', () => {
  beforeEach(() => {
    vi.stubGlobal('WebSocket', Socket);
    vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
    vi.spyOn(identityStore, 'sign').mockResolvedValue(new Uint8Array([1]));
  });
  afterEach(() => {
    localStorage.removeItem('clarity:groups:primary:' + identity.publicKeyBase64);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('waits for a matching snapshot before changing device visibility in a group', async () => {
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const snapshot = (showPresence: boolean) => ({
      type: 'ok', reply: { type: 'snapshot', groups: [{
        ...group, showPresence,
        members: group.members.map(member => ({ ...member, online: showPresence })),
      }] },
    });
    socket.receive({ requestId: 1, result: snapshot(false) });
    const toggle = screen.getByRole('checkbox', { name: 'Show me online from this device' });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    expect(socket.sent[2]).toMatchObject({ command: { type: 'setPresence', groupId: 'g', visible: true } });
    socket.receive({ requestId: 1, result: snapshot(true) });
    expect(toggle).not.toBeChecked();
    socket.receive({ requestId: 2, result: snapshot(true) });
    expect(toggle).toBeChecked();
    expect(screen.getByText('1 online')).toBeVisible();
    fireEvent.click(screen.getByText('Refresh'));
    expect(toggle).toBeDisabled();
    socket.receive({ requestId: 3, result: snapshot(true) });
    expect(toggle).toBeEnabled();
    fireEvent.click(toggle);
    expect(socket.sent[4]).toMatchObject({ command: { type: 'setPresence', groupId: 'g', visible: false } });
    socket.receive({ requestId: 4, result: snapshot(false) });
    expect(toggle).not.toBeChecked();
    expect(screen.queryByText('Online')).toBeNull();
  });

  it('blocks by member or normalized code and can unblock without memberships', async () => {
    const code = 'clr-ABCD-EFGH';
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true);
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const members = [...group.members, { code, role: 'member', online: true }];
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{ ...group, members }] } } });
    expect(screen.getByText('Online')).toBeVisible();
    fireEvent.click(screen.getByText('Block'));
    expect(confirm).toHaveBeenCalledOnce();
    expect(socket.sent[2]).toMatchObject({ command: { type: 'block', code } });
    const blocked = { type: 'ok', reply: { type: 'blocks', codes: [code] } };
    socket.receive({ requestId: 2, result: blocked });
    expect(screen.getByText('Blocked')).toBeVisible();
    expect(screen.queryByText('Online')).toBeNull();
    expect(screen.getByText('0 online')).toBeVisible();
    fireEvent.change(screen.getByLabelText('Friend code to block'), { target: { value: 'abcd efgh' } });
    fireEvent.click(screen.getByText('Block friend'));
    expect(socket.sent[3]).toMatchObject({ command: { type: 'block', code } });
    socket.receive({ requestId: 3, result: blocked });
    fireEvent.click(screen.getByText('Refresh'));
    socket.receive({ requestId: 4, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    expect(screen.queryByText('Block friend')).toBeNull();
    fireEvent.click(screen.getByText('Review blocks'));
    expect(socket.sent[5]).toMatchObject({ command: { type: 'listBlocks' } });
    socket.receive({ requestId: 5, result: blocked });
    fireEvent.click(screen.getByText('Unblock'));
    expect(socket.sent[6]).toMatchObject({ command: { type: 'unblock', code } });
    socket.receive({ requestId: 6, result: { type: 'ok', reply: { type: 'blocks', codes: [] } } });
    expect(screen.getByText('Blocked codes (0/64)')).toBeVisible();
  });

  it.each([true, false])('switches to a recovered account with writable storage = %s', async writable => {
    vi.stubGlobal('crypto', webcrypto);
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    fireEvent.click(screen.getByText('Account recovery'));
    const primary = btoa('r'.repeat(32));
    const warning = vi.spyOn(window, 'alert').mockImplementation(() => {});
    if (!writable) vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('Storage full', 'QuotaExceededError');
    });
    expect(screen.getByLabelText('Recovery code')).toHaveAttribute('type', 'password');
    expect(screen.getByLabelText('Invitation code')).toHaveAttribute('type', 'password');
    const token = 'a'.repeat(64);
    for (const authorized of [false, true]) {
      confirm.mockReturnValue(authorized);
      fireEvent.change(screen.getByLabelText('Recovery code'), { target: { value: token } });
      fireEvent.click(screen.getByText('Recover groups'));
      expect(socket.sent).toHaveLength(authorized ? 3 : 2);
      expect(screen.getByLabelText('Recovery code')).toHaveValue('');
    }
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'recovered', publicKey: primary } } });
    await screen.findByText(/Primary identity/);
    expect(localStorage.getItem('clarity:groups:primary:' + identity.publicKeyBase64)).toBe(writable ? 'recovered:' + primary : null);
    expect(warning).toHaveBeenCalledTimes(writable ? 0 : 1);
    const current = Socket.current;
    current.receive(challenge);
    await screen.findByText(/Connecting/);
    current.receive(ready);
    expect(current.sent[1]).toMatchObject({ actingFor: primary });
    current.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [group] } } });
    fireEvent.click(screen.getByText('Account recovery'));
    expect(screen.getByLabelText('Group account public key')).toHaveValue(primary);
    expect(screen.getByText('Authorize device')).toBeInTheDocument();
    fireEvent.click(screen.getByText('Create recovery code'));
    expect(current.sent[2]).toMatchObject({ actingFor: primary, command: { type: 'issueRecovery' } });
    current.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'recoveryIssued', token: 'new-code' } } });
    expect(screen.getByLabelText('One-time recovery code')).toHaveValue('new-code');
    fireEvent.click(screen.getByText('Hide recovery code'));
    expect(screen.queryByDisplayValue('new-code')).toBeNull();
  });

  it('requires confirmation to grant and revoke another device', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [group] } } });
    fireEvent.click(screen.getByText('Linked devices'));
    const publicKey = btoa('a'.repeat(32));
    for (const authorized of [false, true]) {
      confirm.mockReturnValue(authorized);
      fireEvent.change(screen.getByLabelText('New device public key'), { target: { value: publicKey } });
      fireEvent.click(screen.getByText('Authorize device'));
      expect(socket.sent).toHaveLength(authorized ? 3 : 2);
    }
    expect(socket.sent[2]).toEqual({ requestId: 2, command: { type: 'linkDevice', publicKey } });
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'devices', publicKeys: [publicKey] } } });
    fireEvent.click(screen.getByText('Revoke device'));
    expect(socket.sent[3]).toEqual({ requestId: 3, command: { type: 'revokeDevice', publicKey } });
  });

  it('keeps the local signer when acting for another key, then recovers from revocation', async () => {
    vi.stubGlobal('crypto', webcrypto);
    const primary = btoa('a'.repeat(32));
    localStorage.setItem('clarity:groups:primary:' + identity.publicKeyBase64, primary);
    render(<GroupsRoute />);
    await screen.findByText(/Primary identity/);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    expect(socket.sent[0]).toMatchObject({ publicKey: identity.publicKeyBase64 });
    socket.receive(ready);
    expect(socket.sent[1]).toEqual({ requestId: 1, command: { type: 'list' }, actingFor: primary });
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [group] } } });
    expect(screen.queryByText('Authorize device')).toBeNull();
    expect(screen.queryByText('Create group')).toBeNull();
    fireEvent.click(screen.getByText('Refresh'));
    expect(socket.sent[2]).toMatchObject({ actingFor: primary });
    socket.receive({ requestId: 2, result: { type: 'error', error: 'forbidden' } });
    expect(screen.queryByText('Friends')).toBeNull();
    fireEvent.click(screen.getByText('Use this device instead'));
    expect(Socket.current).not.toBe(socket);
    expect(localStorage.getItem('clarity:groups:primary:' + identity.publicKeyBase64)).toBeNull();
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
