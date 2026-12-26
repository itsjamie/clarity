import { useProgress } from '../../session/groups-context';

/** What happens to a file, and how far it is. The number changes too often to
 * be read out. */
export function Moving({ id, word }: { id: string; word: 'Uploading' | 'Loading' }) {
  const percent = useProgress(id);
  return <>{word}…{percent !== undefined && <span aria-hidden="true"> {percent}%</span>}</>;
}
