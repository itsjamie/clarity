import { useMemo, useState } from 'react';
import type { ChannelMessage, GroupSnapshot } from '@/generated/protocol';
import type { Author } from '../../names';
import { useGroups } from '../../session/groups-context';
import { namesOf, type Names } from './mention-names';
import { readable, withoutPictures } from './message-text';

/** Someone who wrote here, or could. Only a member can be mentioned, and in a
 * direct message that is either of the two. */
export interface Person extends Author { member: boolean }

/** Who is who in one conversation. */
export interface People {
  you: string;
  /** Whether it is only the two of you. */
  direct: boolean;
  find: (code: string) => Person;
  /** A text with their names in place of friend codes. */
  named: (text: string) => string;
  /** The same for a line without pictures, such as a quote. */
  read: (text: string) => string;
  /** The names that a text field can say. */
  names: Names;
}

const none: ChannelMessage[] = [];

/** The people of a conversation. Without messages only who is here counts, and
 * not who wrote before. It stays the same object until one of them is
 * called something else, joins or leaves. The groups change much more often
 * than that, and every message on screen would follow. */
export function usePeople(group: GroupSnapshot, messages = none): People {
  const { author, code: you } = useGroups();
  const now = useMemo(() => {
    const members = new Set(group.direct ? [you, group.direct.peer] : group.members.map(member => member.code));
    const quoted = messages.flatMap(({ reply }) => reply?.kind === 'visible' ? [reply.author] : []);
    const everyone = new Set([you, ...members, ...messages.map(message => message.author), ...quoted]);
    return { you, direct: !!group.direct, everyone: new Map([...everyone].map(code => [code, { ...author(group, code), member: members.has(code) }])) };
  }, [author, group, messages, you]);
  const [shown, show] = useState(now);
  if (shown !== now && !same(shown, now)) show(now);
  return useMemo(() => {
    const find = (code: string) => shown.everyone.get(code) ?? { name: code, former: true, member: false };
    const known = [...shown.everyone].filter(([code, { name, member }]) => member && name !== code).map(([code, { name }]) => ({ code, name }));
    const named = (text: string) => readable(text, code => find(code).member, code => find(code).name);
    return { you: shown.you, direct: shown.direct, find, names: namesOf(known), named, read: text => withoutPictures(named(text)) };
  }, [shown]);
}

type Known = Pick<People, 'you' | 'direct'> & { everyone: ReadonlyMap<string, Person> };

function same(a: Known, b: Known) {
  return a.you === b.you && a.direct === b.direct && a.everyone.size === b.everyone.size && [...b.everyone].every(([code, person]) => {
    const known = a.everyone.get(code);
    return known?.name === person.name && known.former === person.former && known.member === person.member;
  });
}
