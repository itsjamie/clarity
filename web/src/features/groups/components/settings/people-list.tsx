import { useState, type ComponentProps, type ReactNode } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { SearchInput } from '@/components/ui/field';
import { NavRow } from '@/components/ui/nav-row';
import { usePhone } from '@/hooks/use-media';
import { useNames } from '../../session/groups-context';
import { RowList } from './row-list';

/** From here on, typing a name is quicker than looking for it. */
const LONG = 10;

/** People in the order given, with a search above them once there are many. */
export function PeopleList<T extends { code: string }>({ of, people, children, title, note, none, last }: {
  /** Who they are, for the search: "members". */
  of: string; people: readonly T[]; children: (person: T) => ReactNode;
  title?: string; note?: ReactNode;
  /** What to say while there is nobody. */
  none?: ReactNode;
  /** A row after all of them, such as one that adds someone. */
  last?: ReactNode;
}) {
  const { nameOf, sharedName } = useNames();
  const [text, setText] = useState('');
  const wanted = text.trim().toLowerCase();
  const found = people.filter(({ code }) => [nameOf(code), sharedName(code) ?? '', code].some(word => word.toLowerCase().includes(wanted)));
  const search = (people.length >= LONG || text) && <>
    <SearchInput label={'Search ' + of} placeholder={'Search ' + people.length + ' ' + of} value={text} onChange={setText} onKeyDown={event => {
      if (event.key !== 'Escape' || !text) return;
      event.stopPropagation();
      setText('');
    }} />
    <p className="sr-only" role="status">{wanted && found.length + ' found'}</p>
  </>;
  return <RowList title={title} note={note} search={search}>
    {found.map(person => <div key={person.code} className="row-card__item">{children(person)}</div>)}
    {found.length === 0 && (wanted || none) && <p className="quiet row-list__none">{wanted ? <>Nobody here matches “<bdi>{text.trim()}</bdi>”.</> : none}</p>}
    {last}
  </RowList>;
}

/** One of them. Two people can choose the same name, so the code is always
 * there: in a column of its own, or below the name on a phone. */
export function PersonRow({ code, presence, note, state, end, menu }: {
  code: string;
  presence?: ComponentProps<typeof Avatar>['presence'];
  note?: string;
  /** A word about them that matters more than the code, such as "Blocked". */
  state?: string;
  /** What the row ends with: a role, or one small button. */
  end?: ReactNode;
  /** `MenuItem`s, or null for someone in the same list who has none. */
  menu?: ReactNode;
}) {
  const { nameOf } = useNames();
  const phone = usePhone();
  const name = nameOf(code);
  const details = [state, name !== code && <code key="code">{code}</code>].filter(Boolean)
    .map((detail, index) => <span key={index}>{index > 0 && ', '}{detail}</span>);
  return <NavRow avatar={<Avatar name={name} size={phone ? 36 : 28} presence={presence} />}
    label={name} note={note} caption={phone && details.length > 0 && details}
    status={<span className="person__end">{!phone && <span className="person__code">{details}</span>}{end}{menu === null && <span className="person__gap" />}</span>}
    menu={menu ?? undefined} />;
}
