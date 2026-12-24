import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Outlet, Route, Routes } from 'react-router-dom';
import { webcrypto } from 'node:crypto';
import { PROTOCOL_VERSION } from '@/config/environment';
import { identityStore } from '@/lib/presence/presence-service';
import { GroupsRoute } from './groups-route';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';

const audio = vi.hoisted(() => ({
  refresh: vi.fn<() => boolean>(),
  selectInput: vi.fn(), selectOutput: vi.fn(),
  start: vi.fn(), stop: vi.fn(), mute: vi.fn(), down: vi.fn(), up: vi.fn(), setProcessing: vi.fn(),
  changed: vi.fn<(snapshot: Partial<VoiceSnapshot>) => void>(),
}));

vi.mock('@/features/voice/voice-engine', () => ({
  VoicePreferences: class {},
  VoiceEngine: class {
    snapshot = {
      kind: 'connected', sharing: { kind: 'idle' }, screens: [], muted: true, inputs: [], outputs: [], participants: [],
      pushToTalk: false, deafened: false, input: '',
      processing: { echoCancellation: true, autoGainControl: true, noiseSuppression: true },
    };
    constructor(change: (value: unknown) => void) {
      audio.changed = vi.fn((snapshot: Partial<VoiceSnapshot>) => change({ ...this.snapshot, ...snapshot }));
    }
    join(url: string, token: string) {
      audio.start(url, token);
      audio.changed({});
      return Promise.resolve();
    }
    leave() { audio.stop(); return Promise.resolve(); }
    refreshIce = audio.refresh;
    mute = audio.mute;
    setProcessing = audio.setProcessing;
    selectInput = audio.selectInput;
    selectOutput = audio.selectOutput;
    keyDown = audio.down;
    keyUp = audio.up;
    pushToTalk(value: boolean) { audio.changed({ pushToTalk: value }); }
  },
}));

class Socket {
  static OPEN = 1;
  static CLOSING = 2;
  static current: Socket;
  readyState = Socket.OPEN;
  sent: unknown[] = [];
  onmessage?: (event: { data: string }) => void;
  onclose?: (event?: { code: number }) => void;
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
    vi.clearAllMocks();
    vi.stubGlobal('WebSocket', Socket);
    vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
    vi.spyOn(identityStore, 'sign').mockResolvedValue(new Uint8Array([1]));
  });

  it('keeps the page through a throttled poll and the draft through throttled navigation', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const roster = (requestId: number, unread: number) => socket.receive({
      requestId, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
        ...group, channels: [{ id: 't', kind: 'text', name: 'general', unread }],
      }] } },
    });
    roster(1, 0);
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    const message = { author: identity.friendCode, id: 'm', body: 'Old history', sentAt: 100, revision: 0 };
    const page = { type: 'messages', ...target, messages: [message], hasOlder: false };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    expect(screen.getByText('Old history')).toBeVisible();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Unsent' } });
    fireEvent.click(screen.getByText('Edit message'));
    fireEvent.change(screen.getByLabelText('Edit message'), { target: { value: 'half done' } });
    roster(0, 1);
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 3, command: { type: 'history', ...target } });
    socket.receive({ requestId: 3, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.getByLabelText('Edit message')).toHaveValue('half done');
    expect(screen.queryByText(/Too many requests/)).toBeNull();
    expect(screen.getByText('Send')).toBeEnabled();
    fireEvent.click(screen.getByText('Latest messages'));
    socket.receive({ requestId: 4, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.queryByText('Old history')).toBeNull();
    expect(screen.queryByDisplayValue('Unsent')).toBeInTheDocument();
    expect(screen.getByText(/Too many requests/)).toBeVisible();
    expect(screen.getByText('Send')).toBeDisabled();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Still typing' } });
    fireEvent.click(screen.getByText('Retry history'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 5, command: { type: 'history', ...target } });
    socket.receive({ requestId: 5, result: { type: 'ok', reply: { ...page, messages: [] } } });
    expect(screen.getByLabelText('Message')).toHaveValue('Still typing');
    expect(screen.getByText('Send')).toBeEnabled();
    expect(screen.queryByText('Retry history')).toBeNull();
    expect(screen.queryByText(/Too many requests/)).toBeNull();
    unmount();
  });

  it('keeps controls focused through a poll and sends what was chosen meanwhile', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    let requestId = 0;
    const push = (unread: number, id = 0) => socket.receive({
      requestId: id, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
        ...group, channels: [{ id: 't', kind: 'text', name: 'general', unread, notificationMode: 'all' }],
      }] } },
    });
    push(0, ++requestId);
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    const message = { author: identity.friendCode, id: 'm', body: 'Old history', sentAt: 100, revision: 0 };
    const reply = (ack?: string) => socket.receive({ requestId: ++requestId, result: { type: 'ok', reply: {
      type: 'messages', ...target, messages: [{ ...message }], hasOlder: false, ack } } });
    reply();
    const last = () => socket.sent.at(-1) as { command: { type: string; nonce: string } };
    // Each push asks for the page again, as the five-second poll does.
    let unread = 0;
    const poll = () => { push(++unread); expect(last().command.type).toBe('history'); };

    const edit = screen.getByText('Edit message');
    edit.focus();
    poll();
    expect(edit).toHaveFocus();
    expect(screen.getByLabelText('Notifications')).toBeEnabled();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Quick' } });
    fireEvent.click(screen.getByText('Send'));
    expect(last().command.type).toBe('history');
    expect(screen.getByText('Send')).toBeDisabled();
    reply();
    expect(last()).toMatchObject({ command: { type: 'postMessage', body: 'Quick' } });
    reply(last().command.nonce);
    expect(screen.getByLabelText('Message')).toHaveValue('');

    // A held edit that is refused still has its text.
    fireEvent.click(screen.getByText('Edit message'));
    fireEvent.change(screen.getByLabelText('Edit message'), { target: { value: 'better' } });
    poll();
    fireEvent.click(screen.getByText('Save changes'));
    reply();
    expect(last()).toMatchObject({ command: { type: 'editMessage', body: 'better' } });
    socket.receive({ requestId: ++requestId, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.getByLabelText('Edit message')).toHaveValue('better');

    poll();
    fireEvent.click(screen.getByText('Close chat'));
    reply();
    expect(screen.getByRole('button', { name: 'Open general' })).toBeVisible();
    unmount();
  });

  it('never renders a late history reply after a new block closes chat', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const peer = 'clr-CCCC-DDDD';
    const roster = (requestId: number, blocked: boolean) => socket.receive({
      requestId, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
        ...group, channels: [{ id: 't', kind: 'text', name: 'general' }],
        members: [...group.members, { code: peer, role: 'member', online: false, blocked }],
      }] } },
    });
    roster(1, false);
    const open = () => fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    open();
    const page = { type: 'messages', groupId: 'g', channelId: 't', messages: [], hasOlder: false };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Private draft' } });
    fireEvent.click(screen.getByText('Latest messages'));
    roster(0, true);
    expect(screen.queryByLabelText('Message')).toBeNull();
    socket.receive({ requestId: 3, result: { type: 'ok', reply: {
      ...page, messages: [{ id: 'm', author: peer, body: 'Stale message', sentAt: 100 }],
    } } });
    expect(screen.queryByText('Stale message')).toBeNull();
    open();
    socket.receive({ requestId: 4, result: { type: 'ok', reply: page } });
    expect(screen.getByLabelText('Message')).toHaveValue('');
    unmount();
  });

  it('keeps a single history list across refreshes and clears the draft only on acknowledgement', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...group, channels: [{ id: 't', kind: 'text', name: 'general' }],
    }] } } });
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    const message = { author: identity.friendCode, id: 'm', body: '<hello>', sentAt: 100 };
    const page = { type: 'messages', ...target, messages: [message], hasOlder: true };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    expect(screen.getByText('<hello>')).toBeVisible();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Draft' } });
    fireEvent.click(screen.getByText('Older messages'));
    expect(screen.getByLabelText('Message')).toBeEnabled();
    expect(screen.getByText('Send')).toBeDisabled();
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'history', ...target, before: 'm' } });
    socket.receive({ requestId: 3, result: { type: 'ok', reply: { ...page, hasOlder: false, messages: [] } } });
    expect(screen.getByLabelText('Message')).toHaveValue('Draft');
    fireEvent.click(screen.getByText('Send'));
    const sent = socket.sent.at(-1) as { command: { nonce: string } };
    expect(sent).toMatchObject({ command: { type: 'postMessage', ...target, body: 'Draft' } });
    // Disabling the field would drop its focus and the next keystrokes.
    expect(screen.getByLabelText('Message')).toBeEnabled();
    expect(screen.getByText('Send')).toBeDisabled();
    expect(screen.getByLabelText('Message')).toHaveValue('');
    socket.receive({ requestId: 4, result: { type: 'ok', reply: { ...page, ack: sent.command.nonce } } });
    expect(screen.getByLabelText('Message')).toHaveValue('');
    fireEvent.click(screen.getByText('Latest messages'));
    socket.receive({ requestId: 5, result: { type: 'ok', reply: page } });
    expect(screen.getAllByRole('list', { name: 'Channel history' })).toHaveLength(1);
    fireEvent.change(screen.getByLabelText('Search messages'), { target: { value: ' hello ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));
    const search = { type: 'searchMessages', ...target, query: 'hello' };
    expect(socket.sent.at(-1)).toMatchObject({ command: search });
    socket.receive({ requestId: 6, result: { type: 'ok', reply: page } });
    fireEvent.click(screen.getByText('Older messages'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { ...search, before: 'm' } });
    socket.receive({ requestId: 7, result: { type: 'ok', reply: page } });
    expect(screen.getAllByText(message.body)).toHaveLength(1);
    fireEvent.click(screen.getByText('Close chat'));
    expect(screen.queryByLabelText('Message')).toBeNull();
    unmount();
  });

  it('keeps unread history explicit when unfocused and preserves the draft through mark read', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...group, channels: [{ id: 't', kind: 'text', name: 'general', unread: 100 }],
    }] } } });
    expect(screen.getByText('99+ unread')).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    const message = { author: 'peer', id: 'm', body: 'hello', sentAt: 100, unread: true };
    const page = { type: 'messages', ...target, messages: [message], hasOlder: true };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    expect(screen.getByRole('separator', { name: 'New messages' })).toBeVisible();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Draft' } });
    const focused = vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    fireEvent.scroll(window);
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'history' } });
    focused.mockRestore();
    fireEvent.click(screen.getByRole('button', { name: 'Mark read' }));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'markRead', ...target, through: 'm' } });
    socket.receive({ requestId: 3, result: { type: 'ok', reply: { ...page, messages: [{ ...message, unread: false }] } } });
    expect(screen.queryByText('Mark read')).toBeNull();
    expect(screen.getByLabelText('Message')).toHaveValue('Draft');
    unmount();
  });

  it('keeps a follow-up typed during a send through a refusal and an unconfirmed delivery', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...group, channels: [{ id: 't', kind: 'text', name: 'general' }],
    }] } } });
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const page = { type: 'messages', groupId: 'g', channelId: 't', messages: [], hasOlder: false };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    const composer = screen.getByLabelText('Message');
    const type = (value: string) => fireEvent.change(composer, { target: { value } });
    type('hello');
    fireEvent.click(screen.getByText('Send'));
    type('more');
    socket.receive({ requestId: 3, result: { type: 'error', error: 'conflict' } });
    expect(composer).toHaveValue('hello\nmore');
    // A later request does not hide the returned text again.
    fireEvent.click(screen.getByText('Latest messages'));
    expect(composer).toHaveValue('hello\nmore');
    socket.receive({ requestId: 4, result: { type: 'ok', reply: page } });
    type('hello');
    fireEvent.click(screen.getByText('Send'));
    const { command: { nonce } } = socket.sent.at(-1) as { command: { nonce: string } };
    type('follow-up');
    socket.receive({ requestId: 5, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.getByText(/Delivery unconfirmed/)).toBeVisible();
    expect(screen.getByLabelText('Message')).toBe(composer);
    expect(composer).toHaveValue('follow-up');
    expect(screen.getByText('Send')).toBeDisabled();
    fireEvent.click(screen.getByText('Retry send'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'postMessage', body: 'hello', nonce } });
    socket.receive({ requestId: 6, result: { type: 'ok', reply: { ...page, ack: nonce } } });
    expect(screen.getByLabelText('Message')).toBe(composer);
    expect(composer).toHaveValue('follow-up');
    expect(screen.getByText('Send')).toBeEnabled();
    unmount();
  });

  it('edits and confirms deletion for the current revision only, preserving the channel draft', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...group, channels: [{ id: 't', kind: 'text', name: 'general' }],
    }] } } });
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    const original = { author: identity.friendCode, id: 'm', body: 'before', sentAt: 100, revision: 0 };
    const others = [
      { ...original, author: 'peer', id: 'other' },
      { ...original, id: 'legacy', revision: undefined },
    ];
    const page = { type: 'messages', ...target, messages: [...others, original], hasOlder: false };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: page } });
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Draft' } });
    fireEvent.click(screen.getByText('Edit message'));
    expect(screen.getByText('Save changes')).toBeDisabled();
    fireEvent.change(screen.getByLabelText('Edit message'), { target: { value: 'after' } });
    fireEvent.click(screen.getByText('Save changes'));
    expect(socket.sent.at(-1)).toMatchObject({ command: {
      type: 'editMessage', ...target, messageId: 'm', revision: 0, body: 'after',
    } });
    // A refused save returns the text, and the composer never stops working.
    expect(screen.getByLabelText('Edit message')).toHaveAttribute('readonly');
    expect(screen.getByLabelText('Message')).toBeEnabled();
    socket.receive({ requestId: 3, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.getByLabelText('Edit message')).not.toHaveAttribute('readonly');
    expect(screen.getByLabelText('Edit message')).toHaveValue('after');
    fireEvent.click(screen.getByText('Save changes'));
    const changed = { ...page, messages: [...others, { ...original, body: 'after', revision: 1 }] };
    socket.receive({ requestId: 4, result: { type: 'ok', reply: changed } });
    expect(screen.getByText('Edited')).toBeVisible();
    expect(screen.getByText('after')).toBeVisible();
    expect(screen.getByLabelText('Message')).toHaveValue('Draft');
    // Sending clears the composer in place. An open editor is not part of it.
    fireEvent.click(screen.getByText('Edit message'));
    const editor = screen.getByLabelText('Edit message');
    fireEvent.change(editor, { target: { value: 'half done' } });
    const composer = screen.getByLabelText('Message');
    fireEvent.click(screen.getByText('Send'));
    expect(composer).toHaveFocus();
    expect(composer).toHaveValue('');
    const { requestId, command: { nonce } } = socket.sent.at(-1) as { requestId: number; command: { nonce: string } };
    socket.receive({ requestId, result: { type: 'ok', reply: { ...changed, ack: nonce } } });
    expect(screen.getByLabelText('Message')).toBe(composer);
    expect(composer).toHaveValue('');
    expect(composer).toHaveFocus();
    expect(screen.getByLabelText('Edit message')).toBe(editor);
    expect(editor).toHaveValue('half done');
    // New posts can push the message off the page while its edit is open.
    fireEvent.click(screen.getByText('Latest messages'));
    socket.receive({ requestId: requestId + 1, result: { type: 'ok', reply: { ...page, messages: others } } });
    expect(screen.queryByLabelText('Edit message')).toBeNull();
    expect(screen.getByLabelText('Unsaved edit')).toHaveValue('half done');
    fireEvent.click(screen.getByText('Discard edit'));
    expect(screen.queryByLabelText('Unsaved edit')).toBeNull();
    fireEvent.click(screen.getByText('Latest messages'));
    socket.receive({ requestId: requestId + 2, result: { type: 'ok', reply: changed } });
    const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true);
    fireEvent.click(screen.getByText('Delete message'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: requestId + 2 });
    fireEvent.click(screen.getByText('Delete message'));
    expect(socket.sent.at(-1)).toMatchObject({ command: {
      type: 'deleteMessage', ...target, messageId: 'm', revision: 1,
    } });
    confirm.mockRestore();
    expect(composer).toBeEnabled();
    fireEvent.change(composer, { target: { value: 'Next draft' } });
    socket.receive({ requestId: requestId + 3, result: { type: 'ok', reply: { ...page, messages: others } } });
    expect(screen.queryByText('after')).toBeNull();
    expect(screen.queryByText('Edit message')).toBeNull();
    expect(screen.queryByText('Delete message')).toBeNull();
    expect(screen.getByLabelText('Message')).toHaveValue('Next draft');
    unmount();
  });

  it('separates DM requests and conversations from management, and hides them immediately on block', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const peer = 'clr-CCCC-DDDD';
    const shared = { ...group, members: [...group.members, { code: peer, role: 'member', blocked: false, online: false }] };
    const request = { ...group, id: 'dm', name: 'Internal', members: [], direct: { peer, state: 'outgoing' } };
    const snapshot = (requestId: number, ...groups: unknown[]) => socket.receive({
      requestId, result: { type: 'ok', reply: { type: 'snapshot', groups } },
    });
    snapshot(1, shared);
    fireEvent.click(screen.getByText('Request DM'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'requestDirect', groupId: 'g', code: peer } });
    snapshot(2, request, shared);
    expect(screen.queryByText('Request DM')).toBeNull();
    expect(screen.queryByText('Open DM')).toBeNull();
    expect(screen.getByText('Your groups (1)')).toBeVisible();
    fireEvent.click(screen.getByText('Cancel request'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'dismissDirect', id: 'dm' } });
    snapshot(3, { ...request, direct: { peer, state: 'incoming' } });
    expect(screen.queryByText('Create recovery code')).toBeNull();
    expect(screen.queryByText('Authorize device')).toBeNull();
    expect(screen.getByText('Decline DM')).toBeVisible();
    fireEvent.click(screen.getByText('Accept DM'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'acceptDirect', id: 'dm' } });
    snapshot(4, { ...request, direct: { peer, state: 'active' },
      channels: [{ id: 't', name: 'messages', kind: 'text', unread: 1 }] });
    expect(screen.getByText('Your groups (0)')).toBeVisible();
    expect(screen.getByText('1 unread')).toBeVisible();
    expect(screen.queryByText('Group settings')).toBeNull();
    expect(screen.queryByText('Create invitation')).toBeNull();
    expect(screen.getByText('Authorize device')).toBeInTheDocument();
    fireEvent.click(screen.getByText('Open DM'));
    const target = { groupId: 'dm', channelId: 't' };
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'history', ...target } });
    socket.receive({ requestId: 5, result: { type: 'ok', reply: {
      type: 'messages', ...target, messages: [], hasOlder: false,
    } } });
    expect(screen.getByText(/Both participants/)).toBeVisible();
    const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true);
    fireEvent.click(screen.getByText('Block'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 5 });
    fireEvent.click(screen.getByText('Block'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'block', code: peer } });
    confirm.mockRestore();
    socket.receive({ requestId: 6, result: { type: 'ok', reply: { type: 'blocks', codes: [peer] } } });
    expect(screen.queryByText('Open DM')).toBeNull();
    expect(screen.queryByLabelText('Message')).toBeNull();
    // A hidden conversation can still retain grants after the last group is gone.
    fireEvent.click(screen.getByText('Review devices'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'listDevices' } });
    socket.receive({ requestId: 7, result: { type: 'ok', reply: { type: 'devices', publicKeys: ['device'] } } });
    expect(screen.getByText('Revoke device')).toBeInTheDocument();
    unmount();
  });

  it('inserts a mention, labels mentions and keeps drafts and raw unread badges after muting', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const peer = 'clr-CCCC-DDDD';
    const snapshot = (requestId: number, notificationMode: string) => socket.receive({
      requestId, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
        ...group, channels: [{ id: 't', kind: 'text', name: 'general', unread: 2, mentions: 1, notificationMode }],
        members: [...group.members, { code: peer, role: 'member', online: false, blocked: false }],
      }] } },
    });
    snapshot(1, 'mentions');
    snapshot(0, 'mentions');
    expect(screen.getByRole('link', { name: /Friends \/ general.*1 mention/ })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Open general' }));
    const target = { groupId: 'g', channelId: 't' };
    socket.receive({ requestId: 2, result: { type: 'ok', reply: {
      type: 'messages', ...target, hasOlder: false, messages: [
        { id: 'm', author: peer, body: '@' + identity.friendCode, sentAt: 100, mentioned: true },
      ],
    } } });
    expect(screen.getByText('Mentioned you')).toBeVisible();
    const field = screen.getByLabelText('Message');
    fireEvent.change(field, { target: { value: 'é'.repeat(1536) } });
    expect(screen.getByText('Send')).toBeEnabled();
    expect(screen.queryByText(/\/ [\d,]+ bytes/)).toBeNull();
    fireEvent.change(field, { target: { value: 'é'.repeat(1536) + 'a' } });
    expect(screen.getByText('Send')).toBeDisabled();
    expect(screen.getByText(/Message too long/)).toBeVisible();
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Hi' } });
    fireEvent.change(screen.getByRole('combobox', { name: 'Mention' }), { target: { value: peer } });
    expect(screen.getByLabelText('Message')).toHaveValue('Hi @' + peer + ' ');
    fireEvent.change(screen.getByRole('combobox', { name: 'Notifications' }), { target: { value: 'muted' } });
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'setNotifications', ...target, mode: 'muted' } });
    snapshot(3, 'muted');
    expect(screen.queryByRole('navigation', { name: 'Conversation notifications' })).toBeNull();
    expect(screen.getByText('2 unread')).toBeVisible();
    expect(screen.getByText('1 mention')).toBeVisible();
    expect(screen.getByLabelText('Message')).toHaveValue('Hi @' + peer + ' ');
    unmount();
  });

  it('requires a fresh archive open after retirement, hides mutations and confirms erasure', async () => {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const peer = 'clr-CCCC-DDDD';
    const shared = { ...group, members: [...group.members, { code: peer, role: 'member', blocked: false, online: false }] };
    const direct = { ...group, id: 'dm', members: [], channels: [{ id: 't', kind: 'text', name: 'messages' }] };
    const snapshot = (requestId: number, state: string) => socket.receive({
      requestId, result: { type: 'ok', reply: { type: 'snapshot', groups: [
        shared, { ...direct, direct: { peer, state, endedAt: state === 'archived' ? 100 : undefined } },
      ] } },
    });
    const history = (requestId: number) => socket.receive({ requestId, result: { type: 'ok', reply: {
      type: 'messages', groupId: 'dm', channelId: 't', hasOlder: true,
      messages: [{ id: 'm', author: identity.friendCode, body: 'Retained', revision: 1, sentAt: 40 }],
    } } });
    snapshot(1, 'active');
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    fireEvent.click(screen.getByText('End DM'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 1 });
    fireEvent.click(screen.getByText('Open DM'));
    history(2);
    fireEvent.change(screen.getByLabelText('Message'), { target: { value: 'Private draft' } });
    fireEvent.click(screen.getByText('Latest messages'));
    snapshot(0, 'archived');
    history(3);
    expect(screen.queryByText('Retained')).toBeNull();
    expect(screen.queryByDisplayValue('Private draft')).toBeNull();
    expect(screen.getByText('Request DM')).toBeVisible();
    expect(screen.getByText(/^Ended /)).toBeVisible();
    fireEvent.click(screen.getByText('Open archive'));
    history(4);
    expect(screen.getByText('Retained')).toBeVisible();
    expect(screen.getByText('Older messages')).toBeVisible();
    expect(screen.queryByLabelText('Message')).toBeNull();
    for (const action of ['End DM', 'Edit message', 'Delete message', 'Mark read', 'Notifications', 'Send']) {
      expect(screen.queryByText(action)).toBeNull();
    }
    fireEvent.click(screen.getByText('Erase archive'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 4 });
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByText('Erase archive'));
    expect(socket.sent.at(-1)).toMatchObject({ command: { type: 'eraseArchive', id: 'dm' } });
    expect(screen.queryByText('Retained')).toBeNull();
    confirm.mockRestore();
    unmount();
  });

  const voiceSnapshot = { type: 'ok', reply: { type: 'snapshot', groups: [{
    ...group, voiceEnabled: true, channels: [{ id: 'c', kind: 'voice', name: 'Hangout' }, { id: 'd', kind: 'voice', name: 'Games' }],
  }] } };
  const grant = (channelId = 'c') => ({
    type: 'ok', reply: { type: 'voiceJoined', token: 'test-token', channelId, groupId: 'g' },
  });
  it('limits sidebar activity to opted-in members until joined and clears it on disconnect', async () => {
    const sidebar = document.createElement('div');
    render(<MemoryRouter><Routes>
      <Route element={<Outlet context={{ sidebar }} />}>
        <Route index element={<GroupsRoute />} />
      </Route>
    </Routes></MemoryRouter>);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const member = { role: 'member', online: true, blocked: false, voiceChannelId: 'c' };
    socket.receive({ requestId: 1, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...voiceSnapshot.reply.groups[0], members: [...group.members,
        { ...member, code: 'clr-AAAA-CCCC' }, { ...member, code: 'clr-AAAA-DDDD', blocked: true },
        { ...member, code: 'clr-AAAA-EEEE', online: false }],
    }] } } });
    const nav = within(sidebar);
    expect(nav.getByText('Online (1)')).toBeTruthy();
    expect(sidebar.textContent).toContain('clr-AAAA-CCCC');
    expect(sidebar.textContent).not.toMatch(/DDDD|EEEE|Muted|Speaking/u);
    const row = screen.getByText('Join voice · Hangout').parentElement!;
    row.scrollIntoView = vi.fn();
    fireEvent.click(nav.getByText('Voice · Hangout'));
    expect(row).toHaveFocus();
    expect(socket.sent).toHaveLength(2);
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    const local = { identity: 'me', name: identity.friendCode, local: true, muted: true,
      speaking: false, volume: 100, locallyMuted: false };
    act(() => audio.changed({ participants: [local], sharing: { kind: 'paused' } }));
    expect(sidebar.textContent).toContain('Muted');
    expect(sidebar.textContent).toContain('Screen paused');
    act(() => audio.changed({ participants: [{ ...local, muted: false, speaking: true }], sharing: { kind: 'live' } }));
    expect(sidebar.textContent).toContain('Speaking');
    expect(sidebar.textContent).toContain('Sharing screen');
    act(() => socket.close());
    expect(sidebar).toBeEmptyDOMElement();
  });

  async function join() {
    const { unmount } = render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    socket.receive({ requestId: 1, result: voiceSnapshot });
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    expect(socket.sent[2]).toMatchObject({ command: { type: 'joinVoice', groupId: 'g', channelId: 'c' } });
    return { socket, unmount };
  }

  it('starts muted, releases push to talk, switches engines and stops on socket loss', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    expect(audio.start).toHaveBeenCalledWith('ws://' + location.host + '/api/v1/voice', 'test-token');
    expect(document.body.textContent).not.toContain('test-token');
    expect(screen.getByText('Unmute microphone')).toBeEnabled();
    expect(audio.mute).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Push to talk'));
    fireEvent.keyDown(screen.getByLabelText('Invitation code'), { code: 'KeyV' });
    expect(audio.down).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { code: 'KeyV' });
    fireEvent.keyUp(window, { code: 'KeyV' });
    expect(audio.down).toHaveBeenCalledOnce();
    expect(audio.up).toHaveBeenCalledOnce();
    const stale = audio.changed;
    fireEvent.click(screen.getByText('Switch voice · Games'));
    expect(audio.stop).toHaveBeenCalledOnce();
    socket.receive({ requestId: 3, result: grant('d') });
    await screen.findByText('Voice connected');
    act(() => stale({ kind: 'failed' }));
    expect(screen.getByText('Voice connected')).toBeVisible();
    act(() => socket.close());
    expect(audio.stop).toHaveBeenCalledTimes(2);
    expect(screen.queryByText('Voice connected')).toBeNull();
  });

  it('releases talk on text focus and before a control can swallow key-up', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Push to talk'));
    fireEvent.keyDown(window, { code: 'KeyV' });
    const input = screen.getByLabelText('Invitation code');
    fireEvent.focusIn(input);
    expect(audio.up).toHaveBeenCalledOnce();
    const hold = screen.getByText('Hold to talk');
    fireEvent.keyDown(hold, { code: 'KeyV' });
    hold.addEventListener('keyup', event => event.stopPropagation(), { once: true });
    fireEvent.keyUp(hold, { code: 'KeyV' });
    expect(audio.up).toHaveBeenCalledTimes(2);
  });

  it('does not open the microphone for a modified or composing button press', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Push to talk'));
    const hold = screen.getByText('Hold to talk');
    fireEvent.keyDown(hold, { key: 'Enter', isComposing: true });
    fireEvent.keyDown(hold, { key: ' ', ctrlKey: true });
    fireEvent.keyDown(hold, { key: 'Enter', altKey: true });
    expect(audio.down).not.toHaveBeenCalled();
    fireEvent.keyDown(hold, { key: ' ' });
    expect(audio.down).toHaveBeenCalledOnce();
    fireEvent.keyUp(hold, { key: ' ' });
    expect(audio.up).toHaveBeenCalledOnce();
  });

  it('keeps missing audio devices distinct from the selectable system default', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    act(() => audio.changed({ input: 'usb-mic', output: 'usb-out', supportsOutput: true }));
    fireEvent.click(screen.getByText('Audio devices'));
    const input = screen.getByLabelText('Microphone');
    const output = screen.getByLabelText('Speakers');
    expect(input).toHaveDisplayValue('Selected microphone unavailable');
    expect(output).toHaveDisplayValue('Selected speakers unavailable');
    fireEvent.change(input, { target: { value: '' } });
    fireEvent.change(output, { target: { value: '' } });
    expect(audio.selectInput).toHaveBeenCalledWith('');
    expect(audio.selectOutput).toHaveBeenCalledWith('');
  });

  it('shows supported audio settings and prevents publishing during a local test', async () => {
    const { socket } = await join();
    const close = vi.fn().mockResolvedValue(undefined);
    const stop = vi.fn();
    const track = Object.assign(new EventTarget(), { stop, readyState: 'live' });
    const getUserMedia = vi.fn().mockResolvedValue({ getTracks: () => [track], getAudioTracks: () => [track] });
    vi.stubGlobal('AudioContext', class {
      resume() { return Promise.resolve(); }
      close = close;
      createMediaStreamSource() { return { connect: vi.fn() }; }
      createAnalyser() { return { fftSize: 64, getFloatTimeDomainData: vi.fn() }; }
    });
    vi.stubGlobal('navigator', { mediaDevices: {
      getUserMedia, getSupportedConstraints: () => ({ noiseSuppression: true, echoCancellation: true }),
    } });
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Audio devices'));
    expect(screen.queryByText('Automatic gain control')).toBeNull();
    expect(screen.getByLabelText('Echo cancellation')).toBeChecked();
    fireEvent.click(screen.getByLabelText('Noise suppression'));
    expect(audio.setProcessing).toHaveBeenCalledWith({ noiseSuppression: false, echoCancellation: true, autoGainControl: true });
    expect(getUserMedia).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Test microphone'));
    expect(await screen.findByLabelText('Microphone level')).toBeVisible();
    expect(getUserMedia).toHaveBeenCalledOnce();
    expect(screen.getByText('Unmute microphone')).toBeDisabled();
    expect(screen.getByLabelText('Push to talk')).toBeDisabled();
    expect(screen.getByLabelText('Echo cancellation')).toBeDisabled();
    expect(audio.mute).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Stop test'));
    expect(stop).toHaveBeenCalledOnce();
    expect(close).toHaveBeenCalledOnce();
    expect(screen.getByText('Unmute microphone')).toBeEnabled();
    fireEvent.click(screen.getByText('Test microphone'));
    await screen.findByLabelText('Microphone level');
    act(() => socket.close());
    expect(stop).toHaveBeenCalledTimes(2);
    expect(close).toHaveBeenCalledTimes(2);
  });

  it('ignores a cancelled grant, releases it and explains a refusal', async () => {
    const { socket } = await join();
    fireEvent.click(screen.getByText('Leave voice'));
    socket.receive({ requestId: 2, result: grant() });
    expect(audio.start).not.toHaveBeenCalled();
    expect(socket.sent[3]).toMatchObject({ command: { type: 'leaveVoice' } });
    socket.receive({ requestId: 3, result: voiceSnapshot });
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    socket.receive({ requestId: 4, result: { type: 'error', error: 'forbidden' } });
    expect(screen.getByRole('alert')).toHaveTextContent(/Could not join voice/);
  });

  it('does not open media if the socket closes while the voice SDK loads', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    act(() => socket.close());
    await vi.dynamicImportSettled();
    expect(audio.start).not.toHaveBeenCalled();
  });

  it('stops voice on a membership push before the outstanding refresh returns', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Refresh'));
    socket.receive({ requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    expect(audio.stop).toHaveBeenCalledOnce();
    expect(socket.sent).toHaveLength(4);
    socket.receive({ requestId: 3, result: voiceSnapshot });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'leaveVoice' } });
    socket.receive({ requestId: 4, result: voiceSnapshot });
    expect(screen.queryByText('Voice connected')).toBeNull();
    expect(audio.start).toHaveBeenCalledOnce();
  });

  it('drains a queued leave when the refresh that frees the socket also cancels recovery', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Refresh'));
    act(() => audio.changed({ kind: 'failed' }));
    expect(audio.stop).toHaveBeenCalledOnce();
    expect(socket.sent).toHaveLength(4);
    socket.receive({ requestId: 3, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'leaveVoice' } });
    socket.receive({ requestId: 4, result: voiceSnapshot });
    expect(screen.queryByText('Reconnecting voice…')).toBeNull();
  });

  it('discards a grant across channel removal and restoration before admission', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups: [{
      ...group, voiceEnabled: true, channels: [{ id: 'd', kind: 'voice', name: 'Games' }],
    }] } } });
    socket.receive({ requestId: 0, result: voiceSnapshot });
    socket.receive({ requestId: 2, result: grant() });
    await vi.dynamicImportSettled();
    expect(audio.start).not.toHaveBeenCalled();
    expect(socket.sent[3]).toMatchObject({ command: { type: 'leaveVoice' } });
  });

  const unavailable = { type: 'error', error: 'unavailable' };
  it('joins once the channel settles after someone leaves, without showing an error', async () => {
    const { socket } = await join();
    vi.useFakeTimers();
    socket.receive({ requestId: 2, result: unavailable });
    expect(screen.queryByRole('alert')).toBeNull();
    // The command slot can be busy when the retry comes due.
    fireEvent.click(screen.getByText('Refresh'));
    act(() => { vi.advanceTimersByTime(500); });
    expect(socket.sent).toHaveLength(4);
    socket.receive({ requestId: 3, result: voiceSnapshot });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'joinVoice', groupId: 'g', channelId: 'c' } });
    socket.receive({ requestId: 4, result: grant() });
    await act(async () => { await vi.dynamicImportSettled(); });
    expect(screen.getByText('Voice connected')).toBeVisible();
  });

  it.each([['limitReached', /full/], ['conflict', /already in voice elsewhere/], ['forbidden', /check channel access/]])(
    'explains why voice refused to start: %s', async (error, message) => {
      const { socket } = await join();
      socket.receive({ requestId: 2, result: { type: 'error', error } });
      expect(screen.getByRole('alert')).toHaveTextContent(message);
    });

  it('stops retrying a busy channel on leave and reports it after the last attempt', async () => {
    const { socket } = await join();
    vi.useFakeTimers();
    socket.receive({ requestId: 2, result: unavailable });
    fireEvent.click(screen.getByText('Leave voice'));
    act(() => { vi.advanceTimersByTime(4000); });
    expect(socket.sent).toHaveLength(3);
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    for (const [index, delay] of [500, 1000, 1500].entries()) {
      socket.receive({ requestId: 3 + index, result: unavailable });
      act(() => { vi.advanceTimersByTime(delay); });
      expect(socket.sent).toHaveLength(5 + index);
    }
    expect(screen.queryByText(/Voice is busy or unavailable/)).toBeNull();
    socket.receive({ requestId: 6, result: unavailable });
    expect(screen.getByText(/Voice is busy or unavailable/)).toBeVisible();
    act(() => { vi.advanceTimersByTime(4000); });
    expect(socket.sent).toHaveLength(7);
  });

  it('cancels voice recovery when a push disables voice during the retry list request', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    vi.useFakeTimers();
    act(() => audio.changed({ kind: 'failed' }));
    socket.receive({ requestId: 3, result: voiceSnapshot });
    act(() => { vi.advanceTimersByTime(1500); });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'list' } });
    socket.receive({ requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups: [
      { ...voiceSnapshot.reply.groups[0], voiceEnabled: false },
    ] } } });
    socket.receive({ requestId: 4, result: voiceSnapshot });
    act(() => { vi.advanceTimersByTime(5000); });
    expect(socket.sent).toHaveLength(5);
    expect(screen.queryByText('Reconnecting voice…')).toBeNull();
  });

  it('stops locally during a pending refresh and sends leave as soon as the socket is free', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Refresh'));
    fireEvent.click(screen.getByText('Leave voice'));
    expect(audio.stop).toHaveBeenCalledOnce();
    expect(socket.sent).toHaveLength(4);
    socket.receive({ requestId: 3, result: voiceSnapshot });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'leaveVoice' } });
  });

  it('rotates using server time, retries a rejected update and cancels renewal on leave', async () => {
    const { socket } = await join();
    vi.useFakeTimers();
    const settings = {
      serverTimestamp: '2030-01-01T00:00:00Z',
      ice: { expiresAt: '2030-01-01T00:00:20Z', iceServers: [
        { urls: ['turn:relay.test:3478'], username: 'test', credential: 'temporary' },
      ] },
    };
    const renewed = { type: 'ok', reply: { type: 'voiceRefreshed', ...settings } };
    audio.refresh.mockReturnValueOnce(false).mockReturnValueOnce(true);
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { ...grant().reply, ...settings } } });
    await act(async () => { await vi.dynamicImportSettled(); });
    act(() => { vi.advanceTimersByTime(10_000); });
    expect(socket.sent[3]).toMatchObject({ command: { type: 'refreshVoice' } });
    // The timer started this, so it must not interrupt typing.
    expect(document.querySelector('fieldset')).toBeEnabled();
    socket.receive({ requestId: 3, result: renewed });
    expect(audio.refresh).toHaveBeenCalledWith(settings.ice);
    act(() => { vi.advanceTimersByTime(3000); });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'refreshVoice' } });
    socket.receive({ requestId: 4, result: renewed });
    expect(audio.refresh).toHaveBeenCalledTimes(2);
    expect(audio.stop).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Leave voice'));
    socket.receive({ requestId: 5, result: voiceSnapshot });
    act(() => { vi.advanceTimersByTime(12_000); });
    expect(socket.sent).toHaveLength(6);
  });

  it('treats a server policy close as terminal even after media has gone away', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    vi.useFakeTimers();
    act(() => audio.changed({ kind: 'failed' }));
    act(() => socket.onclose?.({ code: 4003 }));
    act(() => { vi.advanceTimersByTime(61_000); });
    expect(screen.getByText('Reconnect')).toBeVisible();
    expect(screen.getByText(/Your access changed/)).toBeVisible();
    expect(Socket.current).toBe(socket);
    expect(audio.start).toHaveBeenCalledOnce();
  });

  it('keeps the access denial when media stops while the socket is closing', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    // The 4003 frame has arrived but the browser is still closing the socket.
    socket.readyState = Socket.CLOSING;
    act(() => audio.changed({ kind: 'failed' }));
    expect(audio.stop).toHaveBeenCalledOnce();
    expect(socket.sent).toHaveLength(3);
    act(() => socket.onclose?.({ code: 4003 }));
    expect(screen.getByText(/Your access changed/)).toBeVisible();
    expect(screen.getByText('Reconnect')).toBeVisible();
    expect(Socket.current).toBe(socket);
  });

  it('still recovers voice when media stops before an interrupted socket closes', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    vi.useFakeTimers();
    socket.readyState = Socket.CLOSING;
    act(() => audio.changed({ kind: 'failed' }));
    act(() => socket.onclose?.({ code: 1006 }));
    expect(screen.getByText('Reconnecting voice…')).toBeVisible();
    act(() => { vi.advanceTimersByTime(1500); });
    expect(Socket.current).not.toBe(socket);
  });

  it('discards a late recovery grant after waking past the deadline', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    vi.useFakeTimers();
    act(() => audio.changed({ kind: 'failed' }));
    socket.receive({ requestId: 3, result: voiceSnapshot });
    act(() => { vi.advanceTimersByTime(1500); });
    expect(socket.sent[4]).toMatchObject({ command: { type: 'list' } });
    socket.receive({ requestId: 4, result: voiceSnapshot });
    expect(socket.sent[5]).toMatchObject({ command: { type: 'joinVoice' } });
    vi.setSystemTime(Date.now() + 61_000);
    socket.receive({ requestId: 5, result: grant() });
    await vi.dynamicImportSettled();
    expect(audio.start).toHaveBeenCalledOnce();
    expect(socket.sent[6]).toMatchObject({ command: { type: 'leaveVoice' } });
    expect(screen.queryByText('Reconnecting voice…')).toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent(/Voice disconnected/);
  });

  it('keeps the page and unsent text while voice reconnects and after it gives up', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    const field = screen.getByLabelText('Invitation code');
    fireEvent.change(field, { target: { value: 'unsent' } });
    vi.useFakeTimers();
    act(() => audio.changed({ kind: 'failed' }));
    expect(document.querySelector('fieldset')).toBeEnabled();
    socket.receive({ requestId: 3, result: voiceSnapshot });
    expect(screen.getByText('Reconnecting voice…')).toBeVisible();
    // One status only, and no second way into a call.
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByText('Join voice · Hangout')).toBeNull();
    expect(screen.getByLabelText('Invitation code')).toBe(field);
    for (let second = 0; second < 61; second++) {
      act(() => { vi.advanceTimersByTime(1000); });
      const { requestId, command } = socket.sent.at(-1) as { requestId: number; command: { type: string } };
      socket.receive({ requestId, result: command.type === 'joinVoice' ? unavailable : voiceSnapshot });
    }
    expect(screen.queryByText('Reconnecting voice…')).toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent(/Voice is busy or unavailable/);
    expect(screen.getByText('Join voice · Hangout')).toBeEnabled();
    expect(screen.getByLabelText('Invitation code')).toBe(field);
    expect(field).toHaveValue('unsent');
  });

  it('keeps recovering voice when the server is busy during a redial', async () => {
    const { socket } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    vi.useFakeTimers();
    act(() => socket.onclose?.({ code: 1006 }));
    let prior = socket;
    for (const error of ['unavailable', 'rateLimited']) {
      act(() => { vi.advanceTimersByTime(4000); });
      const redial = Socket.current;
      expect(redial).not.toBe(prior);
      redial.receive(challenge);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      redial.receive(ready);
      const { requestId, command } = redial.sent.at(-1) as { requestId: number; command: unknown };
      expect(command).toEqual({ type: 'list' });
      redial.receive({ requestId, result: { type: 'error', error } });
      expect(screen.getByText('Reconnecting voice…')).toBeVisible();
      prior = redial;
    }
    act(() => { vi.advanceTimersByTime(10_000); });
    expect(Socket.current).not.toBe(prior);
  });

  it('stops on media failure, membership loss and unmount', async () => {
    const { socket, unmount } = await join();
    socket.receive({ requestId: 2, result: grant() });
    await screen.findByText('Voice connected');
    act(() => audio.changed({ kind: 'failed' }));
    expect(audio.stop).toHaveBeenCalledOnce();
    expect(socket.sent[3]).toMatchObject({ command: { type: 'leaveVoice' } });
    socket.receive({ requestId: 3, result: voiceSnapshot });
    expect(screen.getByText('Reconnecting voice…')).toBeVisible();
    fireEvent.click(screen.getByText('Leave voice'));
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    socket.receive({ requestId: 4, result: grant() });
    await screen.findByText('Voice connected');
    fireEvent.click(screen.getByText('Refresh'));
    socket.receive({ requestId: 5, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    expect(audio.stop).toHaveBeenCalledTimes(2);
    socket.receive({ requestId: 6, result: voiceSnapshot });
    fireEvent.click(screen.getByText('Join voice · Hangout'));
    socket.receive({ requestId: 7, result: grant() });
    await screen.findByText('Voice connected');
    unmount();
    expect(audio.stop).toHaveBeenCalledTimes(3);
  });
  afterEach(() => {
    vi.useRealTimers();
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
    vi.spyOn(window, 'alert').mockImplementation(() => {});
    fireEvent.change(screen.getByLabelText('Friend code to block'), { target: { value: 'abcd' } });
    fireEvent.click(screen.getByText('Block friend'));
    expect(socket.sent).toHaveLength(3);
    expect(screen.getByLabelText('Friend code to block')).toHaveValue('abcd');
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
      expect(screen.getByLabelText('Recovery code')).toHaveValue(authorized ? token : '');
    }
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'recovered', publicKey: primary } } });
    await screen.findByText(/Primary identity/);
    expect(localStorage.getItem('clarity:groups:primary:' + identity.publicKeyBase64)).toBe(writable ? 'recovered:' + primary : null);
    expect(warning).toHaveBeenCalledTimes(writable ? 0 : 1);
    await waitFor(() => expect(Socket.current).not.toBe(socket));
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
      // Declining keeps a long key for another look, and so does a pending request.
      expect(screen.getByLabelText('New device public key')).toHaveValue(publicKey);
    }
    expect(socket.sent[2]).toEqual({ requestId: 2, command: { type: 'linkDevice', publicKey } });
    socket.receive({ requestId: 2, result: { type: 'ok', reply: { type: 'devices', publicKeys: [publicKey] } } });
    expect(screen.getByLabelText('New device public key')).toHaveValue('');
    fireEvent.click(screen.getByText('Revoke device'));
    expect(socket.sent[3]).toEqual({ requestId: 3, command: { type: 'revokeDevice', publicKey } });
  });

  it('keeps a refused invitation code and clears an accepted one', async () => {
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const snapshot = { type: 'ok', reply: { type: 'snapshot', groups: [group] } };
    socket.receive({ requestId: 1, result: snapshot });
    fireEvent.change(screen.getByLabelText('Invitation code'), { target: { value: 'invite' } });
    fireEvent.click(screen.getByText('Join group'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 2, command: { type: 'redeem', token: 'invite' } });
    socket.receive({ requestId: 2, result: { type: 'error', error: 'rateLimited' } });
    expect(screen.getByLabelText('Invitation code')).toHaveValue('invite');
    fireEvent.click(screen.getByText('Join group'));
    expect(socket.sent.at(-1)).toMatchObject({ requestId: 3, command: { type: 'redeem', token: 'invite' } });
    socket.receive({ requestId: 3, result: snapshot });
    expect(screen.getByLabelText('Invitation code')).toHaveValue('');
  });

  it('keeps the local signer when acting for another key, then recovers from revocation', async () => {
    vi.stubGlobal('crypto', webcrypto);
    const primary = btoa('a'.repeat(32));
    localStorage.setItem('clarity:groups:primary:' + identity.publicKeyBase64, primary);
    const previous = Socket.current;
    render(<GroupsRoute />);
    await screen.findByText(/Primary identity/);
    // Resolving the primary renders the label before the session effect
    // necessarily creates its socket. Never replay an earlier test's frames.
    await waitFor(() => expect(Socket.current).not.toBe(previous));
    const socket = Socket.current;
    expect(socket.sent).toHaveLength(0);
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

  it('offers manual copying when the clipboard is unavailable and confirms only a successful retry', async () => {
    vi.stubGlobal('navigator', { ...navigator, clipboard: undefined });
    render(<GroupsRoute />);
    fireEvent.click(screen.getByText('Server setup'));
    const button = screen.getByRole('button', { name: 'Copy' });
    fireEvent.click(button);
    expect(await screen.findByText(/Clipboard blocked/)).toBeVisible();
    const writeText = vi.fn().mockRejectedValueOnce(new Error('Denied')).mockResolvedValue(undefined);
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    fireEvent.click(button);
    expect(writeText).toHaveBeenCalledWith(identity.publicKeyBase64);
    expect(await screen.findByText(/Clipboard blocked/)).toBeVisible();
    fireEvent.click(button);
    expect(await screen.findByText('Copied')).toBeVisible();
    expect(screen.queryByText(/Clipboard blocked/)).toBeNull();
  });

  it('disables invitation actions through a refresh without losing the chosen expiry or join code', async () => {
    render(<GroupsRoute />);
    const socket = Socket.current;
    socket.receive(challenge);
    await screen.findByText(/Connecting/);
    socket.receive(ready);
    const snapshot = { type: 'ok', reply: { type: 'snapshot', groups: [group] } };
    socket.receive({ requestId: 1, result: snapshot });
    const create = screen.getByRole('button', { name: 'Create invitation' });
    const join = screen.getByRole('button', { name: 'Join group' });
    const code = screen.getByLabelText('Invitation code');
    fireEvent.change(code, { target: { value: 'example' } });
    fireEvent.change(screen.getByLabelText('Expires after'), { target: { value: '3600' } });
    fireEvent.click(screen.getByText('Refresh'));
    socket.receive({ requestId: 0, result: snapshot });
    expect(create).toBeDisabled();
    expect(join).toBeDisabled();
    expect(code).toBeEnabled();
    fireEvent.submit(code.closest('form')!);
    socket.receive({ requestId: 2, result: snapshot });
    expect(socket.sent).toHaveLength(3);
    expect(code).toHaveValue('example');
    expect(join).toBeEnabled();
    expect(create).toBeEnabled();
    fireEvent.click(create);
    expect(socket.sent[3]).toEqual({ requestId: 3, command: { type: 'createInvite', groupId: 'g', ttlSeconds: 3600 } });
    expect(create).toBeDisabled();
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
    let finish!: () => void;
    const pending = new Promise<void>(resolve => { finish = resolve; });
    const writeText = vi.fn(() => pending);
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    const copy = within(screen.getByText('Hide code').parentElement!).getByText('Copy');
    fireEvent.click(screen.getByText('Refresh'));
    expect(screen.getByText('Create invitation')).toBeDisabled();
    fireEvent.click(copy);
    expect(writeText).toHaveBeenCalledWith('secret');
    expect(copy).toBeDisabled();
    socket.receive({ requestId: 4, result: { type: 'ok', reply: { type: 'snapshot', groups: [] } } });
    await act(async () => {
      finish();
      await pending;
    });
    expect(screen.queryByText('Copied')).toBeNull();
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
