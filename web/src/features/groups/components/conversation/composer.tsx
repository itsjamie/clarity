import { useEffect, useId, useImperativeHandle, useReducer, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button, IconButton } from '@/components/ui/button';
import { TextArea } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { MessageBox } from '@/components/ui/message-box';
import { Picker } from '@/components/ui/picker';
import { ignoreSecondPress } from '@/components/ui/second-press';
import { Spinner } from '@/components/ui/spinner';
import type { GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { touchFirst } from '@/hooks/use-media';
import { emojiName } from '@/lib/emoji/emoji-list';
import { emojiCalled } from '@/lib/emoji/emoji-search';
import { canDraw, searchOffered } from '@/lib/emoji/offered-emoji';
import { rememberEmoji } from '@/lib/emoji/recent-emoji';
import { filmsScreen } from '@/lib/media/screen-film';
import { isComposing } from '@/utils/composition';
import { recipients } from '../../notifications';
import { messageRoom, replyTarget, resolveReply, validMessage, type ChannelState, type Conversation } from '../../session/channel-machine';
import type { Draft, DraftEvent } from '../../session/drafts-machine';
import { explain } from '../../session/errors';
import { replaceable, sharedFileName, type Selection } from '../../session/file-machine';
import { useGroups, useGroupsSession } from '../../session/groups-context';
import { lengthOf, mediaWords } from '../../session/media-words';
import { gifWord, type GifLink } from '../gifs/gif-link';
import { GifPanel } from '../gifs/gif-panel';
import { AddMenu } from './add-menu';
import { ChosenPicture, type HeldFile } from './chosen-picture';
import { Audience, ReplyRow } from './composer-parts';
import { EmojiPanel } from './emoji-panel';
import { fileSize } from './file-size';
import { coded, fitting, word } from './mention-names';
import { excess } from './message-length';
import { Moving } from './moving';
import { betweenColons, chosen, suggestionTransition } from './suggestion-machine';
import { typeText } from './type-text';
import { usePeople } from './use-people';
import { useTypeAnywhere } from './use-type-anywhere';
import { VoiceRecorder, type Voice } from './voice-recorder';
import { recordsVoice } from './voice-recording';

interface ComposerProps {
  group: GroupSnapshot;
  channel: GroupChannel;
  at: Conversation;
  chat: ChannelState;
  draft: Draft;
  /** What has the focus while someone writes here. */
  writer: RefObject<HTMLElement | null>;
  /** Waits for a press instead of taking the focus. */
  quiet: boolean;
  /** The start of the conversation is on screen, and says who can read it. */
  startShown: boolean;
  /** Up in an empty box, where the cursor has nowhere to go. */
  onUp: () => void;
}

/** How many people or emoji the list has at most. */
const OFFERED = 8;
/** A phone shows its camera roll for the types. */
const VIDEOS = ',.mp4,.m4v,.mov,.webm,video/mp4,video/quicktime,video/webm';

/** Writes to a conversation. Everything here is the draft of that conversation,
 * so it is still there after a look around. A voice message has the place to
 * itself until someone sends it. */
export function Composer(props: ComposerProps) {
  const voice = voiceIn(props.draft.file);
  // Whoever had the recorder goes on with the text.
  const [spoken, speak] = useState(false);
  if (voice && !spoken) speak(true);
  return voice ? <VoiceRecorder key={voice.nonce} voice={voice} {...props} /> : <TextComposer {...props} quiet={props.quiet && !spoken} />;
}

function voiceIn(selection: Selection): Voice | undefined {
  if (selection.kind === 'recording') return selection.of === 'voice' ? selection : undefined;
  if (selection.kind !== 'chosen' || selection.media?.kind !== 'voice') return;
  const { kind, nonce, file, media } = selection;
  return { kind, nonce, file, media };
}

function TextComposer({ group, channel, at, chat, draft, writer, quiet, startShown, onUp }: ComposerProps) {
  const session = useGroupsSession();
  const { code, nameOf } = useGroups();
  const { names } = usePeople(group);
  const input = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(writer, () => input.current!, []);
  const filming = useSyncExternalStore(session.recorder.subscribe, session.recorder.getSnapshot).kind !== 'none';
  const picker = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const list = useId();
  const noteId = useId();
  const replyId = useId();
  const [suggestions, suggest] = useReducer(suggestionTransition, { kind: 'closed' });
  const [crowded, setCrowded] = useState(false);
  const { body, file } = draft;
  const { gifs } = group;
  /** What the server gets. The box shows names, and it wants friend codes. */
  const text = coded(body, names);
  const audience = group.direct ? nameOf(group.direct.peer) : '#' + channel.name;
  const label = 'Message ' + audience;
  const reply = resolveReply(draft.reply, chat);
  // Nobody else has seen a recording. It goes out with a press of its own, and
  // not along with a text.
  const film = 'media' in file && file.media?.recorded ? file.nonce : undefined;
  const kept = film && file.kind === 'chosen';
  const holdsFile = !film && (file.kind === 'chosen' || file.kind === 'retry');
  const spoken = 'media' in file && file.media?.kind === 'voice' ? file.media : undefined;
  /** What someone answers may be gone. Then nothing goes out, and there is no button for it. */
  const lost = reply.kind === 'unavailable';
  const holdsText = validMessage(text);
  const ready = !lost && (holdsText || (holdsFile && !body.trim()));
  const replyTo = reply.kind === 'replying' ? replyTarget(reply) : undefined;

  const people = suggestions.kind === 'open' && suggestions.sign === '@';
  const offered = (suggestions.kind !== 'open' ? []
    : people ? fitting(recipients(group, channel, code), nameOf, suggestions.search) : searchOffered(suggestions.search).map(({ text }) => text)).slice(0, OFFERED);
  const choice = chosen(suggestions, offered);
  const open = offered.length > 0;
  const active = useRef<HTMLLIElement>(null);
  useEffect(() => { active.current?.scrollIntoView?.({ block: 'nearest' }); }, [choice, suggestions]);

  // Opening a conversation is for writing in it. On a touch screen that would
  // cover half of it with a keyboard.
  useEffect(() => { if (!quiet && !touchFirst()) input.current?.focus({ preventScroll: true }); }, [input, quiet]);
  useTypeAnywhere(input);
  // Whoever closed the look at a recording goes on here.
  const before = useRef(film);
  useEffect(() => {
    if (film && film !== before.current && !touchFirst()) input.current?.focus();
    before.current = film;
  }, [film]);

  const write = (text: string) => {
    setCrowded(false);
    session.draft(at, { kind: 'input', body: text });
  };
  const send = () => {
    if (!ready) return;
    if (holdsText) session.post(at, text, replyTo);
    if (holdsFile) session.upload(at, holdsText ? undefined : replyTo);
    // Send goes away, which would drop the focus and the keyboard.
    input.current?.focus();
  };
  const sendGif = (gif: GifLink) => session.post(at, gifWord(gif), replyTo, 'gif');
  const pick = (option: string) => {
    const field = input.current;
    if (!field || suggestions.kind !== 'open') return;
    const { start, search } = suggestions;
    const said = (people ? '@' + word(option, names) : option) + ' ';
    // A space that is there already is the one to go on behind.
    const rest = body.slice(start + 1 + search.length).replace(/^ /u, '');
    suggest({ kind: 'close' });
    field.focus();
    if (people && messageRoom(coded(body.slice(0, start) + said + rest, names)) < 0) return setCrowded(true);
    if (!people) rememberEmoji(option);
    field.setSelectionRange(start, body.length - rest.length);
    typeText(field, said);
  };
  const look = (field: HTMLTextAreaElement) => suggest({ kind: 'text', body: field.value, cursor: field.selectionStart });
  /** Turns ":joy:" into the emoji as soon as the second colon is there. */
  const convert = (field: HTMLTextAreaElement) => {
    const named = betweenColons(body, field.value, field.selectionStart);
    const emoji = named && emojiCalled(named.word).find(canDraw);
    if (!emoji) return;
    rememberEmoji(emoji.text);
    field.setSelectionRange(named.start, field.selectionStart);
    typeText(field, emoji.text);
  };
  const keyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (isComposing(event.nativeEvent)) return;
    if (open) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        return suggest({ kind: 'move', by: event.key === 'ArrowDown' ? 1 : -1, options: offered });
      }
      if ((event.key === 'Enter' || event.key === 'Tab') && choice && !event.shiftKey) {
        event.preventDefault();
        return pick(choice);
      }
      if (event.key === 'Escape') {
        event.stopPropagation();
        return suggest({ kind: 'dismiss' });
      }
    }
    if (event.key === 'ArrowUp' && !body && !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey) {
      event.preventDefault();
      return onUp();
    }
    if (event.key === 'Escape' && reply.kind !== 'plain') {
      event.stopPropagation();
      return answerNobody();
    }
    if (event.key !== 'Enter' || event.shiftKey || touchFirst()) return;
    event.preventDefault();
    if (!event.repeat) send();
  };
  /** The pressed button goes away, so the cursor returns to the text. */
  const goOn = () => { if (!touchFirst()) input.current?.focus(); };
  const drop = (event: DraftEvent) => {
    session.draft(at, event);
    goOn();
  };
  const answerNobody = () => drop({ kind: 'reply', choice: { kind: 'plain' } });
  const problem = problemWith(draft, text, crowded);
  const files = 'file' in file && !kept;

  return (
    <form className="composer" onClick={event => {
      // When a file goes, the reply comes to its place with a cross of its own.
      if ((event.target as Element).closest('.composer__extra button')) ignoreSecondPress(event);
    }} onSubmit={event => {
      event.preventDefault();
      send();
    }}>
      {open && <ul className="composer__suggestions" role="listbox" id={list} aria-label={people ? 'Mention someone' : 'Emoji'}>
        {offered.map(option => <li key={option} ref={option === choice ? active : undefined} role="option" id={list + option} aria-selected={option === choice}
          onPointerMove={() => suggest({ kind: 'point', option })} onPointerDown={event => event.preventDefault()} onClick={event => {
            // The next key is for the text.
            if (event.detail > 0) ignoreSecondPress(event);
            pick(option);
          }}>
          {people ? <>
            <Avatar name={nameOf(option)} size={24} />
            <bdi>{nameOf(option)}</bdi>
            {/* Two people have this name. */}
            {nameOf(option) !== word(option, names) && <code className="quiet">{option}</code>}
          </> : <><span className="composer__emoji" aria-hidden="true">{option}</span> {emojiName(option)}</>}
        </li>)}
      </ul>}
      <MessageBox ref={box} ready={ready} above={<div className="composer__extras" data-pair={(reply.kind === 'replying' && file.kind === 'chosen' && !kept) || undefined}>
        <ReplyRow id={replyId} group={group} reply={reply} onCancel={answerNobody} />
        {'file' in file && <div className="composer__extra">
          {spoken ? <Icon name="mic" size={16} /> : <ChosenPicture file={file} />}
          <span className="composer__extra-text"><bdi>{spoken ? mediaWords('voice', spoken.milliseconds) : file.file.name}</bdi> <span className="quiet"><FileState file={file} /></span></span>
          {(file.kind === 'reading' || file.kind === 'sending') && <Spinner />}
          {file.kind === 'retry' && <Button size="sm" onClick={() => {
            session.upload(at);
            goOn();
          }}>Try again</Button>}
          {kept && !filming && <Button size="sm" onClick={() => session.recorder.show(at, file)}>Review and send</Button>}
          <IconButton icon="close" label={file.kind === 'sending' || (file.kind === 'retry' && file.media?.recorded) ? 'Cancel upload' : 'Remove file'} size="sm" onClick={() => drop({ kind: 'file', event: { kind: 'cancel' } })} />
        </div>}
      </div>}>
        <input hidden ref={picker} type="file" aria-label="Choose a file" accept={'.png,.jpg,.jpeg,.txt' + (group.media ? VIDEOS : '')} onChange={event => {
          const picked = event.target.files?.[0];
          if (picked) session.choose(at, picked);
          event.target.value = '';
          input.current?.focus();
        }} />
        <AddMenu full={'file' in file} disabled={!replaceable(file)} onFile={() => picker.current?.click()}
          onVoice={group.media && recordsVoice() ? () => session.record(at) : undefined}
          filming={filming} onScreen={filmsScreen(group.media?.size ?? 0) ? () => session.recorder.ask(at) : undefined} />
        <TextArea bare autoGrow maxRows={8} ref={input} aria-label={label} placeholder={label} value={body}
          enterKeyHint={touchFirst() ? 'enter' : 'send'} aria-autocomplete="list" aria-controls={open ? list : undefined}
          aria-activedescendant={open && choice ? list + choice : undefined}
          aria-describedby={reply.kind === 'plain' ? noteId : replyId + ' ' + noteId}
          aria-invalid={(!!text.trim() && !holdsText) || undefined}
          onChange={event => {
            write(event.target.value);
            look(event.target);
            if (!(event.nativeEvent as InputEvent).isComposing) convert(event.target);
          }}
          onSelect={event => look(event.currentTarget)} onBlur={() => suggest({ kind: 'close' })} onKeyDown={keyDown}
          onPaste={event => {
            const { clipboardData } = event;
            if (!replaceable(file)) return;
            const pasted = pastedFile(clipboardData);
            if (!pasted || hasWords(clipboardData.getData('text/html'))) return;
            event.preventDefault();
            session.choose(at, pasted);
          }} />
        {gifs && !lost && <Picker beside={box} field={input} trigger={props => <IconButton {...props} icon="gif" label="Add a GIF" />}>
          {place => <GifPanel place={place} pass={gifs} onPick={sendGif} />}
        </Picker>}
        <Picker beside={box} field={input} trigger={props => <IconButton {...props} icon="smile" label="Add an emoji" />}>
          {place => <EmojiPanel place={place} onPick={(emoji, stay) => {
            rememberEmoji(emoji);
            typeText(input.current!, emoji, { stay });
          }} />}
        </Picker>
      </MessageBox>
      <div className="composer__note">
        <p id={noteId} data-told={(startShown && !problem && !files) || undefined}>
          {problem && <span className="composer__problem">{problem} </span>}
          {(!problem || files) && <Audience group={group} file={files} />}
        </p>
        {!files && !problem && !lost && <p className="composer__keys">
          {open ? 'Enter to choose · Esc to dismiss' : 'Enter to send · Shift+Enter for a new line'}
        </p>}
      </div>
      {/* The message with the file says it to everyone who sees it. */}
      <p className="sr-only" role="status">{file.kind === 'sent' && 'File shared.'}</p>
    </form>
  );
}

/** What a file is, or what happens to it. */
function FileState({ file }: { file: HeldFile }) {
  switch (file.kind) {
    case 'reading': return 'Getting it ready…';
    case 'sending': return <Moving id={file.nonce} word="Uploading" />;
    default: return (file.media?.kind === 'video' ? lengthOf(file.media.milliseconds) + ', ' : '') + fileSize(file.file.size);
  }
}

/** Why the text or the file cannot go out as it is. */
function problemWith({ file, refusal }: Draft, text: string, crowded: boolean): ReactNode {
  const over = excess(text);
  // The number changes with every key, and nobody wants to hear that each time.
  if (!refusal && !crowded && over) return <><span role="alert">Too long</span> by {over}. Shorten it to send it.</>;
  const words = refusal ? 'Not sent. ' + explain({ type: 'postMessage' }, refusal === 'stale' ? { kind: 'unsent', reason: 'stale' } : { kind: 'refused', error: refusal })
    : crowded ? 'Shorten your message to add this mention.'
      : text.trim() && !validMessage(text) ? 'This message has characters that can’t be sent.'
        : (file.kind === 'invalid' || file.kind === 'retry') && file.error;
  return words && <span role="alert">{words}</span>;
}

/** A screenshot can arrive as a clipboard item alone, with no filename. The
 * server needs an extension matching the bytes, even when the browser gives
 * the picture a generic name such as "blob". */
function pastedFile({ files, items }: DataTransfer) {
  const file = files?.[0] ?? Array.from(items ?? []).find(item => item.kind === 'file' && item.type.startsWith('image/'))?.getAsFile();
  if (!file) return;
  const own = file.name.match(/\.(?:png|jpe?g)$/iu)?.[0];
  let ending = own;
  if (file.type === 'image/png') ending = '.png';
  if (file.type === 'image/jpeg' && !/\.jpe?g$/iu.test(file.name)) ending = '.jpg';
  if (!ending) return file;
  const name = sharedFileName(own ? file.name.slice(0, -own.length) : '', ending, 'Pasted image');
  return name === file.name ? file : new File([file], name, { type: file.type });
}

/** Word and Excel add a picture of the text that someone copied. A picture from
 * a page can come with its address as a text, but there are no words in its markup. */
function hasWords(markup: string) {
  return !!new DOMParser().parseFromString(markup, 'text/html').body.textContent?.trim();
}
