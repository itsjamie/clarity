import { useNames } from '../../session/groups-context';

const { compare } = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });

/** Sorts friend codes by the names that belong to them. */
export function usePeopleByName() {
  const { nameOf } = useNames();
  return (a: string, b: string) => compare(nameOf(a), nameOf(b));
}
