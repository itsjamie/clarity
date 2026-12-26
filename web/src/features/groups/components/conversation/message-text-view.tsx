import { memo, useContext, type MouseEvent } from 'react';
import { ButtonLink } from '@/components/ui/button';
import { useGroups } from '@/features/groups/session/groups-context';
import { useOpenRoom } from '@/lib/rooms/open-room';
import { Gif } from '../gifs/gif';
import { GifPass } from '../gifs/gif-pass';
import { found, onlyEmoji, textParts, type TextPart } from './message-text';
import { useTabStop } from './tab-stop';
import type { People } from './use-people';

interface MessageTextProps {
  body: string;
  people: People;
  edited?: boolean;
  /** What someone searched for. It stands out. */
  term?: string;
}

/** What someone wrote. Text stays text: nothing in it can become markup. */
export const MessageText = memo(function MessageText({ body, people, edited = false, term }: MessageTextProps) {
  const pass = useContext(GifPass);
  const parts = textParts(body, code => people.find(code).member);
  return (
    <div className="message__text" dir="auto" data-emoji={onlyEmoji(body) || undefined}>
      {parts.map((part, index) => <Part key={index} part={part} people={people} term={term} pass={pass} below={!!pass && parts[index - 1]?.kind === 'gif'} />)}
      {edited && <span className="message__edited"> (edited)</span>}
    </div>
  );
});

interface PartProps {
  part: TextPart;
  people: People;
  term?: string;
  /** Shows GIFs. */
  pass?: string;
  /** Comes after a picture, and so on a new line anyway. */
  below: boolean;
}

function Part({ part, people, term, pass, below }: PartProps) {
  switch (part.kind) {
    case 'text': return <Marked text={below ? part.text.replace(/^[^\S\n]*\n?/u, '') : part.text} term={term} />;
    // An edit can put another GIF in the place of one.
    case 'gif': return pass ? <Gif key={part.gif.name} gif={part.gif} pass={pass} /> : <OpenGif href={part.href} />;
    case 'person': return <bdi className="message__person" data-you={part.code === people.you || undefined}>@{people.find(part.code).name}</bdi>;
    case 'link': return <TextLink {...part} term={term} />;
    case 'invitation': return <Invitation {...part} />;
    case 'code': {
      const code = <code dir="ltr"><Marked text={part.text} term={term} /></code>;
      return part.block ? <pre className="message__code">{code}</pre> : code;
    }
  }
}

const away = { target: '_blank', rel: 'noopener noreferrer' };

function OpenGif({ href }: { href: string }) {
  return <ButtonLink to={href} size="sm" icon="gif" title={href} tabIndex={useTabStop()} {...away}>Open GIF</ButtonLink>;
}

/** Another tab is up to the browser. */
const asksForTab = (event: MouseEvent) => event.ctrlKey || event.metaKey || event.shiftKey || event.altKey;

/** Shows the group first, and nobody joins before they say so. A call goes on. */
function Invitation({ code, href }: { code: string; href: string }) {
  const { go } = useGroups();
  return <ButtonLink to={href} size="sm" icon="people" tabIndex={useTabStop()} onClick={(event: MouseEvent) => {
    if (asksForTab(event)) return;
    event.preventDefault();
    go({ kind: 'invitation', code });
  }}>Open invitation</ButtonLink>;
}

function TextLink({ to, text, href, term }: Extract<TextPart, { kind: 'link' }> & { term?: string }) {
  const openRoom = useOpenRoom();
  const tabIndex = useTabStop();
  if (to === 'room') return <ButtonLink to={href} size="sm" icon="share-screen" tabIndex={tabIndex} onClick={(event: MouseEvent) => {
    if (asksForTab(event)) return;
    event.preventDefault();
    openRoom(href);
  }}>Join room</ButtonLink>;
  // The address says where a link really goes, also when its letters look like others.
  return <a href={href} title={href.includes('://xn--') || href.includes('.xn--') ? href : undefined} tabIndex={tabIndex} {...away}><Marked text={text} term={term} /></a>;
}

function Marked({ text, term }: { text: string; term?: string }) {
  if (!term) return text;
  return found(text, term).map((words, index) => index % 2 ? <mark key={index}>{words}</mark> : words);
}
