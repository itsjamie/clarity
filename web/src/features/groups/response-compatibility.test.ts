import Ajv2020 from 'ajv/dist/2020.js';
import schema from '@/generated/group-response.schema.json';
import validate from '@/generated/group-response-validator.js';
import type { ChannelMessage, GroupChannel, GroupResponse, GroupSnapshot } from '@/generated/protocol';

// Compiled the way generate-validators.mjs does.
const compile = (source: object) =>
  new Ajv2020({ allErrors: true, strict: false, validateFormats: false }).compile(source);

// The validator of a client that was built before these fields.
const compileWithout = (fields: (defs: typeof schema.$defs) => [{ properties: object }, string][]) => {
  const before = structuredClone(schema);
  for (const [{ properties }, field] of fields(before.$defs)) {
    expect(properties).toHaveProperty(field);
    delete (properties as Record<string, unknown>)[field];
  }
  return compile(before);
};

const variant = ({ oneOf }: typeof schema.$defs.GroupReply, type: string) =>
  oneOf.find(({ properties }) => properties.type.const === type)!;

const member = { code: 'clr-AAAA-BBBB', role: 'owner', blocked: false, online: false } as const;
const group: GroupSnapshot = {
  id: 'g', name: 'Friends', members: [member], bans: ['clr-CCCC-DDDD'], channels: [], invites: [], showPresence: false,
};
const pair: GroupSnapshot = { ...group, id: 'dm', members: [], bans: [], direct: { peer: 'clr-EEEE-FFFF', state: 'active' } };
const snapshot = (...groups: GroupSnapshot[]): GroupResponse =>
  ({ requestId: 0, result: { type: 'ok', reply: { type: 'snapshot', groups } } });
const older = snapshot(group, pair);
const newer = snapshot(
  { ...group, members: [{ ...member, name: 'Mara' }], banNames: [{ code: 'clr-CCCC-DDDD', name: 'Zed' }], gifs: 'pass' },
  { ...pair, direct: { ...pair.direct!, name: '' }, gifs: 'pass' },
);
const blocks: GroupResponse = { requestId: 1, result: { type: 'ok', reply: {
  type: 'blocks', codes: ['clr-EEEE-FFFF'], names: [{ code: 'clr-EEEE-FFFF', name: 'Dan' }],
} } };
const channel: GroupChannel = { id: 'c', name: 'general', kind: 'text', unread: 0, mentions: 0 };
const message: ChannelMessage = {
  id: 'm', author: 'clr-AAAA-BBBB', body: 'Friday', sentAt: 1, revision: 1, reactions: [{ reaction: 'like', count: 1, mine: true }],
};
const page = (only: ChannelMessage, activity?: number): GroupResponse =>
  ({ requestId: 1, result: { type: 'ok', reply: { type: 'messages', groupId: 'g', channelId: 'c', messages: [only], hasOlder: false, activity } } });
const fiveChoices = [snapshot({ ...group, channels: [channel] }), page(message)];
const anyEmoji = [
  snapshot({ ...group, channels: [{ ...channel, activity: 3 }] }),
  page({ ...message, emojiReactions: [{ emoji: '👍', by: ['clr-AAAA-BBBB'] }, { emoji: '🦊', by: ['clr-EEEE-FFFF'] }] }, 3),
];
const publicKeys = ['key-of-a-phone', 'key-of-a-laptop'];
const olderDevices: GroupResponse = { requestId: 2, result: { type: 'ok', reply: { type: 'devices', publicKeys } } };
const newerDevices: GroupResponse = { requestId: 2, links: true, result: { type: 'ok', reply: {
  type: 'devices', publicKeys, names: [{ publicKey: 'key-of-a-phone', name: 'Pixel 9, Chrome' }],
  link: { id: '0f1e', usedBy: 'key-of-a-phone' },
} } };

describe('group responses between versions', () => {
  it('lets a client from before shared names and GIFs read a server that has them', () => {
    const previous = compileWithout(({ GroupMember, DirectConversation, GroupSnapshot: Snapshot, GroupReply }) =>
      [[GroupMember, 'name'], [DirectConversation, 'name'], [Snapshot, 'banNames'], [Snapshot, 'gifs'], [variant(GroupReply, 'blocks'), 'names']]);
    for (const response of [older, newer, blocks]) expect(previous(response)).toBe(true);
    expect(previous({ requestId: 0, result: { type: 'ok', reply: { type: 'snapshot' } } })).toBe(false);
  });

  it('lets a client that knows five reactions read a server with any emoji', () => {
    const previous = compileWithout(({ GroupChannel: Channel, ChannelMessage: Message, GroupReply }) =>
      [[Channel, 'activity'], [Message, 'emojiReactions'], [variant(GroupReply, 'messages'), 'activity']]);
    for (const response of [...fiveChoices, ...anyEmoji]) expect(previous(response)).toBe(true);
  });

  it('reads servers from before shared names, GIFs and any emoji', () => {
    for (const response of [older, newer, blocks, ...fiveChoices, ...anyEmoji]) expect(validate(response)).toBe(true);
  });

  it('lets a client from before device links read a server that has them', () => {
    const before = structuredClone(schema);
    const { GroupReply } = before.$defs;
    const known = GroupReply.oneOf.filter(({ properties }) => !properties.type.const.startsWith('deviceLink'));
    expect(GroupReply.oneOf.length - known.length).toBe(2);
    GroupReply.oneOf = known;
    const devices = known.find(({ properties }) => properties.type.const === 'devices')!;
    for (const [{ properties }, field] of [
      [devices, 'names'], [devices, 'link'], [before, 'links'],
    ] as [{ properties: Record<string, unknown> }, string][]) {
      expect(properties[field]).toBeDefined();
      delete properties[field];
    }
    const previous = compile(before);
    for (const response of [olderDevices, newerDevices]) expect(previous(response)).toBe(true);
  });

  it('reads a server from before device links', () => {
    expect(validate(olderDevices)).toBe(true);
    expect(validate(newerDevices)).toBe(true);
  });

  // One closed object would end the session of every installed client as soon
  // as a server adds a field.
  it('keeps every response open to fields that are added later', () => {
    const closed: string[] = [];
    const visit = (value: unknown, path: string) => {
      if (typeof value !== 'object' || value === null) return;
      if ('additionalProperties' in value || 'unevaluatedProperties' in value) closed.push(path);
      for (const [key, child] of Object.entries(value)) visit(child, path + '/' + key);
    };
    visit(schema, '');
    expect(closed).toEqual([]);
  });
});
