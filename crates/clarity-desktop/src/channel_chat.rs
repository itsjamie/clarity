//! Conversations: the open one, the ones left behind, and the messages on
//! their way. Drawing them is in `channel_view.rs`.
//!
//! All share one authenticated connection, apart from the roster's and the
//! call's. [`Chats::drive`] runs every frame: it applies answers, connects
//! and sends the next request. Drawing only reads, and leaves what the user
//! chose in the conversation for the next `drive`.
use super::{
    Link, Reach, Reply, Socket, Trouble, Wire,
    screen_recorder::{End, Home, WithPicture},
    still_drawn,
};
use crate::ui::ignore_second_press;
use clarity_client::presence::MediaFile;
use clarity_protocol::{
    ChannelKind, ChannelMessage, GifLink, GroupChannel, GroupCommand, GroupError, GroupReply,
    GroupSnapshot, Media, ReplyTarget,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use uuid::Uuid;

#[path = "channel_arrivals.rs"]
mod arrivals;
#[path = "can_record.rs"]
mod can_record;
#[path = "channel_composer.rs"]
mod composer;
#[cfg(any(test, debug_assertions))]
#[path = "channel_demo.rs"]
pub(super) mod demo;
#[path = "channel_drop.rs"]
mod drops;
#[path = "emoji_panel.rs"]
mod emoji;
#[path = "message_field.rs"]
mod field;
#[path = "channel_files.rs"]
mod files;
#[path = "mentions.rs"]
mod mentions;
#[path = "message_change.rs"]
mod message_change;
#[path = "channel_pictures.rs"]
mod pictures;
#[path = "playing.rs"]
mod playing;
#[path = "message_reactions.rs"]
mod reactions;
#[path = "channel_readings.rs"]
mod readings;
#[path = "message_row.rs"]
mod row;
#[path = "channel_scroll.rs"]
mod scroll;
#[path = "channel_search.rs"]
mod search;
#[path = "channel_view.rs"]
mod view;
#[path = "picture_viewer.rs"]
mod viewer;
#[path = "message_words.rs"]
mod words;
use arrivals::Arrivals;
use can_record::CanRecord;
pub use emoji::{AtHand, Keep};
use files::Add;
pub(super) use files::audience;
use message_change::{Change, Target};
pub(super) use pictures::Pictures;
pub(super) use playing::Playing;
use reactions::{Reactions, Wish};
use readings::{Before, REFRESH, Readings, Sight};
use scroll::{Heights, Scroll};
use search::Search;
pub(super) use viewer::Viewer;

/// How many conversations keep their page after they were left, besides the
/// ones that hold something the user wrote.
const KEPT: usize = 8;

#[cfg(all(test, windows))]
#[path = "linked_chat_test.rs"]
mod linked;

/// The open conversation and the ones left behind.
///
/// ```text
/// open A  --open B-->                        A is left behind, B continues or starts
/// left A  --open A-->                        back where it was, and reads what is new
/// left A  --nothing written, 8 newer-->      forgotten
/// any     --membership or channel is gone--> dropped, with its draft and pending answer
/// any     --the conversation is archived-->  dropped. The archive opens only on request
/// any     --someone there is newly blocked--> its page is dropped and read again
/// any     --server, identity or account-->   all are dropped
/// ```
///
/// A recording of the screen that the server does not have yet is the one thing
/// that outlives a dropped conversation. The recorder takes it back.
///
/// A conversation keeps its draft, reply, open edit, chosen file, unsent
/// messages and page. All of it lives in memory only, per group and channel.
/// One request runs at a time, over one connection, and the conversation
/// that asked owns its answer. A conversation left behind reads nothing, but
/// the messages and reactions on their way from it still go out.
#[derive(Default)]
pub(super) struct Chats {
    pub(super) link: Link<Socket>,
    ear: Ear,
    open: Option<Conversation>,
    /// Oldest first.
    kept: Vec<Conversation>,
    can_record: CanRecord,
    /// Recordings of the screen that the recorder shows again, because their conversation is gone or
    /// somebody wants to see one before it goes out.
    unseen: Vec<(Home, MediaFile)>,
}

/// Whether the connection of the conversations hears when one of them changes.
/// Each connection has numbers of its own, so those that come with the roster
/// of the app say nothing about a page that was read here. The first list on
/// this connection makes the server count for it and send every change.
///
/// ```text
/// Deaf   --the app's roster has numbers-->          Off
/// any    --the app's roster has none-->             Deaf    an older server
/// Off    --a page is here, and nothing else to do-> Asked
/// Asked  --the list-->                              On
/// Asked  --anything else-->                         Later
/// Later  --a minute, on screen-->                   Asked
/// any    --the connection ends-->                   Off, or Deaf as before
/// ```
///
/// No terminal state. Until it is On, pages come without a number and are read
/// again every five seconds.
#[derive(Default)]
enum Ear {
    #[default]
    Deaf,
    Off,
    Asked(oneshot::Receiver<Reply>),
    On,
    Later(Instant),
}

pub(super) struct Conversation {
    access: Access,
    group: String,
    channel: String,
    editor: Uuid,
    /// What the server would get. The field shows names in place of the codes in it.
    draft: String,
    picking: mentions::Picking,
    reply: ReplyChoice,
    /// Messages the server has not confirmed, oldest first.
    outbox: VecDeque<Outgoing>,
    reactions: Reactions,
    search: Search,
    change: Change,
    /// One at a time is open, for the message box or for a message.
    emoji: emoji::EmojiPanel,
    /// About emoji, for the next frame of the app.
    keeps: Vec<Keep>,
    arrivals: Arrivals,
    /// What just happened, for somebody who listens.
    said: Option<view::Said>,
    files: files::Files,
    cursor: Cursor,
    news: News,
    /// The message that Tab stops at. The newest one, if this is gone or None.
    stop: Option<String>,
    /// Chosen on screen, for the next `drive`.
    asked: Option<Request>,
    heights: Heights,
    /// The last frame that drew this conversation.
    drawn: Option<u64>,
    /// The last frame that showed the newest message in the focused window.
    /// A scrolled, covered or closed page stops renewing it.
    tail_seen: Option<u64>,
    state: State,
}

/// Where the words go that the user types.
///
/// ```text
/// any   --the user comes here | answers someone-->                    Composer
/// any   --an edit, a reply or the search closes-->                    Composer
/// any   --the user agrees to delete a message-->                      Composer
/// any   --the user attaches, sends, takes something back, or
///         uses a button that goes away then-->                        Composer
/// any   --the find shortcut-->                                        Search
/// any   --an edit opens-->                                            Edit
/// Here  --Esc, when nothing is open-->                                Composer
/// Composer | Search | Edit  --that field is drawn and takes them-->   Here
/// any   --the user puts the cursor in the message box-->              Here
/// any   --another conversation is on screen-->                        Away
/// ```
///
/// Only the user moves the cursor. They come to a conversation by opening it,
/// or by waiting at its place for the first list or for the answer to a
/// message request. One that opens because access to another was lost leaves
/// the cursor alone, or words meant for one place would end up in the other.
/// A button that goes away by itself does not move it either, because the key
/// that is just being pressed was meant for the button. While they are Here
/// and no text field has the cursor, words that they type go to the message
/// box. An archive has none, so there its newest message stands in for it, and
/// before that is here the place where it will be. Whoever leaves that place
/// is Here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Cursor {
    #[default]
    Away,
    Here,
    Composer,
    Search,
    Edit,
}

impl Cursor {
    /// True once, when the field that is being drawn should have it.
    fn arrives(&mut self, field: Self) -> bool {
        let here = *self == field;
        if here {
            *self = Self::Here;
        }
        here
    }
}

/// Where the first message is that came while nobody looked. A line stands
/// above it.
///
/// ```text
/// Unknown  --the first page since the user came-->         as that page says
/// Looking  --the next page-->                              as that page says
/// Nothing | Above | Seen
///          --new messages while the end is out of view-->  as that page says
///          --new messages while it is in view-->           the same. They see what comes
/// Above    --the line is in view-->                        Seen
/// any      --the user writes | marks all as read-->        Nothing
/// any      --another conversation is on screen-->          Unknown
/// ```
///
/// A page says Above at its first new message, or Nothing without one. When
/// all of it is new and there is more before it, it says Looking. Then the
/// page before is read at once, until there are `FAR` messages, and nothing
/// marks itself read, because the server forgets with that what was new. With
/// that many the line stands above the oldest one, and says that there are
/// more. Reading does not take the line away, or it would be gone before
/// anybody could see it.
#[derive(Debug, Default, PartialEq, Eq)]
enum News {
    #[default]
    Unknown,
    Looking,
    Nothing,
    /// Further up than the reader has been.
    Above {
        first: String,
        /// How many new messages follow the line.
        count: usize,
        /// There are some before it as well.
        more: bool,
    },
    Seen(String),
}

impl News {
    /// It does not read a whole year to find where they begin.
    const FAR: usize = 300;

    /// A page is drawn for the first time. `watched` says that its end was in
    /// view until now.
    fn follow(&mut self, page: &Page, watched: bool) {
        let first = page.first_unread();
        let looks = matches!(self, Self::Unknown | Self::Looking);
        if !looks && (watched || first.is_none()) {
            return;
        }
        let more = first == Some(0) && page.has_older;
        *self = match first {
            None => Self::Nothing,
            Some(_) if more && page.messages.len() < Self::FAR => Self::Looking,
            Some(at) => Self::Above {
                first: page.messages[at].id.clone(),
                count: page.unread().count(),
                more,
            },
        };
    }

    /// What somebody misses who has not seen the line.
    fn missed(&self) -> Option<(&str, String)> {
        let Self::Above { first, count, more } = self else {
            return None;
        };
        let words = match (more, count) {
            (true, count) => format!("More than {count} new messages"),
            (false, 1) => "1 new message".to_owned(),
            (false, count) => format!("{count} new messages"),
        };
        Some((first, words))
    }

    fn sighted(&mut self) {
        if let Self::Above { first, .. } = self {
            *self = Self::Seen(std::mem::take(first));
        }
    }

    fn clear(&mut self) {
        *self = Self::Nothing;
    }

    /// The line is above this message.
    fn above(&self, id: &str) -> bool {
        matches!(self, Self::Above { first, .. } | Self::Seen(first) if first == id)
    }
}

/// Immutable for one open conversation. Archives only permit history reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    Writable,
    Archive,
}

/// A message the user sent, until the server confirms it. Its ID, text and
/// reply never change, so trying again cannot post it twice.
struct Outgoing {
    nonce: String,
    body: String,
    reply: Option<Answered>,
    /// When it was sent, for the page and for how long it has been waiting.
    stamp: u64,
    since: Instant,
    delivery: Delivery,
}

/// ```text
/// Waiting  --its turn-->                    sent, see `Request::Send`
/// Waiting  --confirmed-->                   gone
/// Waiting  --refused | unconfirmed-->       Failed
/// Failed   --try again-->                   Waiting, with the same ID
/// Failed   --edit-->                        gone, its text is back in the composer
/// Failed   --discard-->                     gone
/// any      --the conversation is denied-->  gone
/// ```
///
/// Only the first message goes out, so they stay in order, and a failed one
/// holds up the rest. Nothing is ever sent again by itself. The first one is
/// on its way while `State::Pending` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delivery {
    Waiting,
    Failed(GroupError),
}

/// The message somebody is answering, as it was then.
#[derive(Clone)]
struct Answered {
    target: ReplyTarget,
    author: String,
    body: String,
    sent_at: u64,
}

/// Plain or Replying to one revision. Select replaces the choice. Cancel,
/// sending and denial clear it. No terminal states. A target that the page
/// shows to be changed or gone cannot be sent. One from before the page can,
/// and the server decides. The message on its way keeps the exact revision it
/// answers.
#[derive(Default)]
enum ReplyChoice {
    #[default]
    Plain,
    Replying(Answered),
}

impl ReplyChoice {
    fn select(&mut self, message: &ChannelMessage) {
        if let Some(revision) = message.revision {
            *self = Self::Replying(Answered {
                target: ReplyTarget {
                    id: message.id.clone(),
                    revision,
                },
                author: message.author.clone(),
                body: message.body.clone(),
                sent_at: message.sent_at,
            });
        }
    }
    fn clear(&mut self) {
        *self = Self::Plain;
    }
    fn answered(&self) -> Option<&Answered> {
        match self {
            Self::Plain => None,
            Self::Replying(answered) => Some(answered),
        }
    }
    #[cfg(test)]
    fn target(&self) -> Option<&ReplyTarget> {
        self.answered().map(|answered| &answered.target)
    }
    fn valid_on(&self, page: &Page) -> bool {
        let Some(Answered {
            target, sent_at, ..
        }) = self.answered()
        else {
            return true;
        };
        let shown = page.messages.iter().find(|m| m.id == target.id);
        match (shown, page.messages.first()) {
            (Some(message), _) => message.revision == Some(target.revision),
            (None, first) => first.is_some_and(|first| *sent_at < first.sent_at),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Matching(String),
}

impl std::fmt::Debug for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => "All",
            Self::Matching(_) => "Matching",
        })
    }
}

/// Allowed lets a focused view of the tail mark itself read, once `News` knows
/// where the new messages begin. A refused or interrupted marker waits in
/// Paused, so it cannot loop. The next page starts over. "Mark as read" works
/// in both.
#[derive(Default, PartialEq, Eq)]
enum AutoMark {
    #[default]
    Allowed,
    Paused,
}

#[derive(Default)]
struct Page {
    auto_mark: AutoMark,
    scroll: Scroll,
    /// What of it is in view. None before it is drawn.
    sight: Option<Sight>,
    /// It was on screen, and `News` knows about it.
    seen: bool,
    filter: Filter,
    messages: Vec<ChannelMessage>,
    readings: Readings,
    has_older: bool,
    before: Before,
}

impl Page {
    /// A search is over, and no message matches.
    fn found_nothing(&self) -> bool {
        matches!(self.filter, Filter::Matching(_)) && self.messages.is_empty() && !self.has_older
    }

    /// The history up to now, and no part of it or results.
    fn is_latest(&self) -> bool {
        self.before.is_none() && matches!(self.filter, Filter::All)
    }

    /// The message was in view when it was drawn last.
    fn shows(&self, id: &str) -> bool {
        let place = |id: &str| self.messages.iter().position(|m| m.id == id);
        let Some((first, last)) = &self.sight else {
            return false;
        };
        (place(first)..=place(last)).contains(&place(id))
    }

    fn older(&self) -> Option<Request> {
        self.has_older.then_some(())?;
        Some(self.fetch(Some(self.messages.first()?.id.clone())))
    }

    /// The request for a press. Its answer brings along what is in view.
    fn react(&self, wish: Wish) -> Request {
        let before = readings::around(&self.messages, self.sight.as_ref(), &wish.message);
        Request::React(wish, before)
    }

    /// Puts the messages of an answer in the place of those on this page, up to `before`. What is
    /// missing among them is gone.
    fn replace(&mut self, part: Vec<ChannelMessage>, has_older: bool, before: &str) {
        let place = |id: &str| self.messages.iter().position(|m| m.id == id);
        let Some(end) = place(before) else { return };
        let start = part.first().and_then(|first| place(&first.id));
        let start = start.filter(|start| *start < end).unwrap_or(0);
        if start == 0 {
            self.has_older = has_older;
        }
        self.messages.splice(start..end, part);
    }

    fn merge(&mut self, mut old: Page, request: &Request) {
        if old.filter != self.filter {
            return;
        }
        if old.readings.is_lost() && self.messages.iter().all(reactions::few) {
            // The server went back to an older version. It ends the connection over a command that
            // the messages from before would allow.
            for message in &mut old.messages {
                message.emoji_reactions = None;
            }
        }
        self.readings.follow(std::mem::take(&mut old.readings));
        self.sight = old.sight.take();
        if matches!(
            request,
            Request::Read(Some(_)) | Request::Search(_, Some(_))
        ) && old.older().as_ref() == Some(request)
        {
            let ids: std::collections::HashSet<_> = old.messages.iter().map(|m| &m.id).collect();
            self.messages.retain(|m| !ids.contains(&m.id));
            self.has_older &= !self.messages.is_empty();
            self.scroll = old.scroll;
            self.before = old.before;
            self.messages.append(&mut old.messages);
            return;
        }
        if let Request::Refresh(Some(before)) | Request::React(_, Some(before)) = request {
            old.replace(std::mem::take(&mut self.messages), self.has_older, before);
            old.readings = std::mem::take(&mut self.readings);
            old.sight = self.sight.take();
            *self = old;
            return;
        }
        // Wherever the reader is, a page that replaces this one starts there.
        self.scroll = std::mem::take(&mut old.scroll);
        if !matches!(request, Request::Search(..) | Request::Read(Some(_)))
            && self.has_older
            && let Some(first) = self.messages.first()
            && let Some(index) = old.messages.iter().position(|m| m.id == first.id)
        {
            old.messages.truncate(index);
            if matches!(request, Request::Mark(_)) {
                for m in &mut old.messages {
                    m.unread = Some(false);
                }
            }
            old.messages.append(&mut self.messages);
            self.messages = old.messages;
            self.has_older = old.has_older;
        }
    }

    /// Forgets a message and those before it.
    fn cut(&mut self, id: &str) {
        if let Some(at) = self.messages.iter().position(|m| m.id == id) {
            self.messages.drain(..=at);
            self.has_older = true;
        }
    }

    /// The part in view that has to be read again, or if `all` of it has to.
    fn old(&self, all: bool) -> Option<Before> {
        self.readings.old(&self.messages, self.sight.as_ref(), all)
    }

    fn fetch(&self, before: Option<String>) -> Request {
        match &self.filter {
            Filter::All => Request::Read(before),
            Filter::Matching(term) => Request::Search(term.clone(), before),
        }
    }

    fn message(&self, id: &str) -> Option<&ChannelMessage> {
        self.messages.iter().find(|m| m.id == id)
    }

    fn unread(&self) -> impl Iterator<Item = &ChannelMessage> {
        self.messages.iter().filter(|m| m.unread == Some(true))
    }

    fn first_unread(&self) -> Option<usize> {
        self.messages.iter().position(|m| m.unread == Some(true))
    }

    /// Whether a message from this time would be here, so that it is gone if it is not.
    fn covers(&self, sent_at: u64) -> bool {
        let first = self.messages.first();
        matches!(self.filter, Filter::All)
            && self.before.is_none()
            && (!self.has_older || first.is_some_and(|first| first.sent_at < sent_at))
    }

    fn mark(&self, include_older: bool) -> Option<Request> {
        if !matches!(self.filter, Filter::All) || self.before.is_some() {
            return None;
        }
        if !(include_older && self.has_older) {
            self.first_unread()?;
        }
        Some(Request::Mark(self.messages.last()?.id.clone()))
    }
}

/// A change noticed while an answer is on its way.
enum RefreshHint {
    None,
    Unread(u32),
    Manual,
}

impl RefreshHint {
    fn needs_read(&self, page: &Page) -> bool {
        page.is_latest()
            && match self {
                Self::None => false,
                Self::Manual => true,
                Self::Unread(count) => page.unread().count() != *count as usize,
            }
    }
}

/// Reads of the page that is shown, and what they leave behind.
///
/// ```text
/// Initial  --at once-->                      Pending   the latest page
/// Ready    --the user asks-->                Pending   page, search, mark or change
/// Ready    --a reaction waits-->             Pending   see `reactions::Presses`
/// Ready    --a message waits-->              Pending   send
/// Ready    --its time, while visible-->      Pending   reload what is in view. That is a minute,
///                                                      or 5 seconds without numbers
/// Ready    --another number in a roster-->   Ready     reload what is in view at once, see
///                                                      `Readings`
/// Ready    --the unread count changed-->     Ready     reload at once
/// Ready    --connection lost-->              Ready     reload once it is back
/// Pending  --the matching answer-->          Ready
/// Pending  --the user closes the search-->   Pending   for an answer nobody waits for
/// Pending  --a timed reload failed-->        Ready     and the timer tries again
/// Pending  --its part has no end any more--> Ready     without that part, and reload at once
/// Pending  --a read marker failed-->         Ready     marking waits for the next page
/// Pending  --a message failed-->             Ready     see `Delivery`
/// Pending  --a reaction failed-->            Ready     its message says so, and reload at once
/// Pending  --anything else failed-->         Retry     with the page still there
/// Pending  --a message changed or is gone--> Retry     the latest page, at once
/// Retry    --its time | the user asks-->     Pending   always a read, never a write
/// Pending  --refused | nonsense-->           Denied    draft and messages are gone too
/// Denied   --the user opens it again-->      Initial
/// any      --newly blocked person-->         Initial   the draft stays
/// ```
///
/// - Pending owns a unique receiver. Only a matching channel and message ID
///   enter Ready.
/// - The page stays on screen until an answer replaces it.
/// - Only the latest page can be marked read, through its last ID. Marking
///   by itself needs an unread post there and a focused view of the final
///   post's lower edge, with its attachment, preview and reactions. The user
///   can also cover unread posts on earlier pages.
/// - Edits and deletions need the current revision. Reactions belong to the
///   message, and each server gets only the command that its page shows it to
///   know. All of them, and a sent message, leave the draft alone.
/// - A malformed answer to a read marker waits for the user, so it cannot
///   drive a loop of writes.
/// - A latest read or new search that finds nothing means that the channel
///   itself is gone.
/// - Searches keep their filter on reload and older pages and never mark
///   read. The history waits behind them, see `Search`. An edit or deletion
///   made in them changes both. Reaching the top adds the page before and
///   keeps the tail live. A reload replaces what it overlaps. Nothing but the
///   user moves the reader, see `Scroll`.
/// - A count or number that changes while Pending is remembered, and causes at
///   most one more read if the answer still disagrees. A manual refresh wins.
/// - Archives allow only latest, search and older reads. Nothing new comes
///   there, so a page that is here never reloads by itself.
#[derive(Default)]
enum State {
    #[default]
    Initial,
    Ready {
        page: Page,
        due: Instant,
    },
    Pending {
        request: Request,
        previous: Option<Page>,
        hint: RefreshHint,
        /// The number in the last roster since the request went out.
        heard: Option<u32>,
        /// So that a page which takes long to load says so.
        since: Instant,
        rx: oneshot::Receiver<Reply>,
    },
    Retry {
        request: Request,
        error: GroupError,
        page: Option<Page>,
        again: Again,
    },
    Denied(GroupError),
}

/// When a failed read is tried again. The user can always ask sooner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Again {
    At(Instant),
    WhenAsked,
}

impl State {
    /// The page on screen.
    fn page(&self) -> Option<&Page> {
        match self {
            Self::Ready { page, .. }
            | Self::Retry {
                page: Some(page), ..
            }
            | Self::Pending {
                previous: Some(page),
                ..
            } => Some(page),
            _ => None,
        }
    }

    fn page_mut(&mut self) -> Option<&mut Page> {
        match self {
            Self::Ready { page, .. }
            | Self::Retry {
                page: Some(page), ..
            }
            | Self::Pending {
                previous: Some(page),
                ..
            } => Some(page),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Request {
    /// A part of the displayed page once more, without moving the reader.
    Refresh(Before),
    Apply(Target),
    /// The first press of a message that has some.
    React(Wish, Before),
    Read(Option<String>),
    Search(String, Option<String>),
    Mark(String),
    /// The first message of the outbox.
    Send(String),
    /// Was for search results that are closed by now. Its answer changes
    /// nothing, unless it is a refusal.
    Left,
}

pub(super) const MAX_MESSAGE_BYTES: usize = 3072;

/// A character that the server takes. Nobody can see the others.
fn printed(ch: char) -> bool {
    !ch.is_control() || matches!(ch, '\n' | '\t')
}

/// What goes out for a draft: without the space around it, and without
/// characters that nobody can see.
fn tidy(draft: &str) -> String {
    let printed: String = draft.chars().filter(|ch| printed(*ch)).collect();
    printed.trim_start_matches('\n').trim_end().to_owned()
}

fn valid(body: &str) -> bool {
    !body.trim().is_empty() && body.len() <= MAX_MESSAGE_BYTES && body.chars().all(printed)
}

impl Chats {
    /// The open one first.
    fn all(&mut self) -> impl Iterator<Item = &mut Conversation> {
        self.open.iter_mut().chain(&mut self.kept)
    }

    pub(super) fn showing(&self, group: &str, channel: &str) -> bool {
        self.open
            .as_ref()
            .is_some_and(|chat| chat.is(group, channel))
    }

    pub(super) fn has_draft(&self, group: &str, channel: &str) -> bool {
        self.open
            .iter()
            .chain(&self.kept)
            .any(|chat| chat.is(group, channel) && chat.unsent())
    }

    /// Something somebody wrote in any conversation has not gone out.
    pub(super) fn has_drafts(&self) -> bool {
        let mut all = self.open.iter().chain(&self.kept);
        all.any(|chat| chat.unsent() || !chat.change.idle())
    }

    /// The conversation whose newest message was on screen in the previous
    /// frame, or already in this one.
    pub(super) fn reading(&self, frame: u64) -> Option<(&str, &str)> {
        let chat = self.open.as_ref()?;
        chat.tail_seen
            .is_some_and(|seen| seen + 1 >= frame)
            .then_some((&chat.group, &chat.channel))
    }

    /// Shows a conversation. The same one again changes nothing.
    pub(super) fn open(&mut self, group: &str, channel: &str, access: Access) {
        let same = |chat: &Conversation| chat.is(group, channel) && chat.access == access;
        if self.open.as_ref().is_some_and(same) {
            return;
        }
        let next = match self.kept.iter().position(same) {
            Some(i) => {
                let mut chat = self.kept.remove(i);
                chat.resume(Instant::now());
                chat
            }
            None => Conversation::new(group, channel, access),
        };
        if let Some(mut left) = self.open.replace(next) {
            left.leave();
            self.kept.push(left);
        }
        while self.kept.iter().filter(|chat| !chat.holds()).count() > KEPT {
            let oldest = self.kept.iter().position(|chat| !chat.holds());
            self.kept.remove(oldest.expect("counted above"));
        }
    }

    /// The user came to this group's conversation, so typing goes there. A
    /// message request has none yet, and what was open before stays quiet.
    pub(super) fn arrive(&mut self, group: &str) {
        if let Some(chat) = self.open.as_mut().filter(|chat| chat.group == group) {
            chat.cursor = Cursor::Composer;
        }
    }

    /// Whether the server has read markers left to move in this conversation.
    pub(super) fn can_mark_read(&self, group: &str, channel: &GroupChannel) -> bool {
        let chat = self
            .open
            .as_ref()
            .filter(|chat| chat.is(group, &channel.id));
        chat.is_some_and(|chat| chat.mark_all(channel).is_some())
    }

    /// The user is done with everything in the open conversation.
    pub(super) fn mark_read(&mut self, group: &str, channel: &GroupChannel) {
        let chat = self
            .open
            .as_mut()
            .filter(|chat| chat.is(group, &channel.id));
        if let Some(chat) = chat
            && let Some(mark) = chat.mark_all(channel)
        {
            chat.news.clear();
            chat.asked = Some(mark);
        }
    }

    /// Closes the top-most thing in the open conversation.
    pub(super) fn escape(&mut self) -> bool {
        self.open.as_mut().is_some_and(|chat| chat.escape())
    }

    pub(super) fn roster_changed(
        &mut self,
        old: &[GroupSnapshot],
        new: &[GroupSnapshot],
        now: Instant,
    ) {
        self.reconcile(new);
        let mut channels = new.iter().flat_map(|group| &group.channels);
        self.ear
            .told(channels.any(|channel| channel.activity.is_some()));
        let mut unheard = false;
        for chat in self.all() {
            if newly_blocked(old, new, &chat.group) {
                unheard |= chat.pending();
                chat.hide_history();
            }
        }
        self.abandon(unheard);
        let Some(chat) = &self.open else { return };
        let unread = |groups: &[GroupSnapshot]| {
            groups
                .iter()
                .filter(|g| g.id == chat.group)
                .flat_map(|g| &g.channels)
                .find(|c| c.id == chat.channel && c.kind == ChannelKind::Text)
                .and_then(|c| c.unread)
                .unwrap_or_default()
        };
        let count = unread(new);
        if count != unread(old) {
            self.hint(RefreshHint::Unread(count), now);
        }
    }

    pub(super) fn refresh_latest(&mut self, now: Instant) {
        self.hint(RefreshHint::Manual, now);
    }

    fn hint(&mut self, next: RefreshHint, now: Instant) {
        let Some(chat) = &mut self.open else { return };
        if chat.access != Access::Writable {
            return;
        }
        match &mut chat.state {
            State::Ready { page, due } if next.needs_read(page) => {
                page.readings.more();
                *due = now;
            }
            State::Pending { hint, .. } if !matches!(hint, RefreshHint::Manual) => {
                *hint = next;
            }
            _ => {}
        }
    }

    /// Drops whatever the account can no longer read, or no longer the way
    /// it was opened.
    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        let mut unheard = false;
        let mut keep = |chat: &mut Conversation| {
            let readable = chat.readable(groups);
            if !readable {
                unheard |= chat.pending();
                self.unseen.extend(chat.rescue());
            }
            readable
        };
        self.open.take_if(|chat| !keep(chat));
        self.kept.retain_mut(|chat| keep(chat));
        self.abandon(unheard);
    }

    /// Nobody may read the answer on its way, and its worker ends with it.
    /// The others get a new one at once.
    fn abandon(&mut self, unheard: bool) {
        if unheard {
            self.link = Link::default();
            self.ear.closed();
        }
    }

    /// Takes what the server tells about the open conversation on this connection.
    fn listen(&mut self, now: Instant) {
        let listed = self.ear.answered(now);
        let pushed = self.link.socket().and_then(|socket| socket.roster(false));
        let Some(chat) = &mut self.open else { return };
        for groups in [listed, pushed].into_iter().flatten() {
            let own = groups.iter().filter(|group| group.id == chat.group);
            let own = own.flat_map(|group| &group.channels);
            let own = own.filter(|channel| channel.id == chat.channel);
            if let Some(number) = own.filter_map(|channel| channel.activity).next() {
                chat.heard(number);
            }
        }
    }

    pub(super) fn drive(
        &mut self,
        ctx: &egui::Context,
        wire: &Wire,
        playing: &mut Playing,
        now: Instant,
    ) {
        // Read this before the answer. A worker can answer and then close,
        // and its answer must not be mistaken for a lost one.
        let ended = self.link.socket().and_then(|s| s.ended());
        let mut answered = false;
        for chat in self.all() {
            answered |= chat.take_reply(now);
        }
        if answered {
            self.link.answered();
        }
        self.listen(now);
        if let Some(why) = ended {
            self.closed(why, now);
        }
        let audio = &wire.store.settings.audio;
        let video = self.open.as_ref().and_then(|chat| chat.files.video_here());
        playing.drive(audio, video, |origin, latest| self.keeps(origin, latest));
        for chat in self.open.iter_mut().chain(&mut self.kept) {
            if matches!(chat.state, State::Denied(_))
                && let Some(recording) = chat.rescue()
            {
                self.unseen.push(recording);
                // The recorder had its turn in this frame.
                ctx.request_repaint();
            }
            chat.drive_files(ctx, wire, now);
            if let Some(start) = chat.files.take_start() {
                let origin = playing::Origin {
                    group: chat.group.clone(),
                    channel: chat.channel.clone(),
                    id: start.id,
                    sent_at: start.sent_at,
                };
                playing.start(ctx, origin, start.clip, start.at);
            }
        }
        let visible = self.in_view(ctx);
        let video = self.open.as_ref().and_then(|chat| chat.files.video_here());
        if let Some(player) = video.and_then(|id| playing.player(id))
            && !visible
            && playing::sounds(player)
        {
            player.pause();
        }
        match self.next(visible, now) {
            Next::Nothing => {}
            Next::At(wake) => ctx.request_repaint_after(wake.saturating_duration_since(now)),
            Next::Listen => self.ask_to_hear(now),
            Next::Send {
                index,
                request,
                asked,
            } => {
                let reached = self.link.reach(ctx, wire, asked, now);
                self.send(index, request, reached, now);
            }
        }
    }

    /// What can be recorded in this group.
    fn offers(&mut self, ctx: &egui::Context, group: &GroupSnapshot) -> files::Offers {
        if group.media.is_none() {
            return files::Offers::default();
        }
        self.can_record.poll(ctx);
        self.can_record.offers()
    }

    /// A voice message is being recorded.
    pub(super) fn hear(&self) -> bool {
        self.open.as_ref().is_some_and(|chat| chat.files.hears())
    }

    /// Nobody sees the red dot of the recorder any more.
    pub(super) fn stop_voice(&mut self) {
        if let Some(chat) = &mut self.open {
            chat.files.leave_voice();
        }
    }

    /// Whether a voice message can still be heard. A conversation that was forgotten or has no page takes
    /// nothing away, and neither does a page that begins after the message. But then only the
    /// `latest` one stays, because nobody finds the others there. The draft of a conversation that
    /// was left is out of sight.
    fn keeps(&self, origin: &playing::Origin, latest: bool) -> bool {
        let Some(sent_at) = origin.sent_at else {
            return self.open.as_ref().is_some_and(|chat| {
                chat.is(&origin.group, &origin.channel) && chat.files.chose(&origin.id)
            });
        };
        let mut all = self.open.iter().chain(&self.kept);
        let Some(chat) = all.find(|chat| chat.is(&origin.group, &origin.channel)) else {
            return true;
        };
        let Some(page) = chat.state.page() else {
            return !matches!(chat.state, State::Denied(_));
        };
        match page.message(&origin.id) {
            Some(message) => matches!(message.media, Some(Media::Available { .. })),
            None => (latest || chat.searching()) && !page.covers(sent_at),
        }
    }

    /// The card of this message, or of a draft with this nonce, was on screen since this frame.
    fn shows(&self, origin: &playing::Origin, since: u64) -> bool {
        self.open.as_ref().is_some_and(|chat| {
            chat.is(&origin.group, &origin.channel)
                && chat.drawn.is_some_and(|frame| frame >= since)
                && chat.shows(&origin.id)
        })
    }

    /// Brings the reader of the open conversation to this message, also out of a search. Older ones
    /// may not be on the page any more.
    fn go_to(&mut self, group: &str, channel: &str, id: &str) {
        let open = self.open.as_mut();
        let Some(chat) = open.filter(|chat| chat.is(group, channel)) else {
            return;
        };
        chat.close_search();
        if let Some(page) = chat
            .state
            .page_mut()
            .filter(|page| page.message(id).is_some())
        {
            page.scroll.show(id);
        }
    }

    /// Keeps the place for a recording in the open conversation, as what goes out next there.
    /// Returns what names it. None while there is a file already.
    pub(super) fn record(&mut self) -> Option<String> {
        self.open.as_mut()?.files.record()
    }

    /// Whether that place is still kept. It goes with its conversation.
    pub(super) fn records(&self, nonce: &str) -> bool {
        let mut all = self.open.iter().chain(&self.kept);
        all.any(|chat| chat.files.records(nonce))
    }

    /// The recording is there. None if somebody discarded it, or why there is none.
    pub(super) fn recorded(
        &mut self,
        nonce: &str,
        result: Result<Option<MediaFile>, &'static str>,
    ) {
        if let Some(chat) = self.all().find(|chat| chat.files.records(nonce)) {
            chat.files.recorded(nonce, result);
        }
    }

    /// The recording of the screen that the user has seen waits in the message box, or goes out at
    /// once. Then the text that is being written stays where it is.
    pub(super) fn recorded_screen(
        &mut self,
        ctx: &egui::Context,
        home: Home,
        end: End<WithPicture>,
    ) {
        let nonce = &home.nonce;
        let seen = self.in_view(ctx);
        if let Some(chat) = &mut self.open
            && chat.files.records(nonce)
            && seen
        {
            // The look had the keyboard. Whoever closed it goes on with the text.
            chat.cursor = Cursor::Composer;
        }
        let (file, sends) = match end {
            End::Nothing => return self.recorded(nonce, Ok(None)),
            End::Kept(file) => (file, false),
            End::Sent(file) => (file, true),
        };
        let Some(chat) = self.all().find(|chat| chat.files.records(nonce)) else {
            return self.unseen.push((home, file.0));
        };
        chat.files.recorded_screen(nonce, file);
        if sends {
            chat.go_to_latest();
            chat.files
                .send(String::new(), chat.reply.answered().cloned());
            chat.reply.clear();
        }
    }

    /// Some conversation has a recording that the server does not have yet, or had one of the
    /// screen before it went away.
    pub(super) fn has_recording(&self) -> bool {
        let mut all = self.open.iter().chain(&self.kept);
        !self.unseen.is_empty() || all.any(|chat| chat.files.has_recording())
    }

    pub(super) fn discard_recordings(&mut self) {
        self.unseen.clear();
        self.all().for_each(|chat| chat.files.discard_recording());
    }

    /// "Review and send" at the recording that waits in the open conversation. Its place there is
    /// kept.
    pub(super) fn review(&mut self, group: &GroupSnapshot) {
        let Some(chat) = &mut self.open else { return };
        if let Some((nonce, film)) = chat.files.review() {
            let most = group.media.as_ref().map(|media| media.size as usize);
            let largest = most.unwrap_or(film.bytes.len());
            self.unseen.push((chat.home(nonce, largest), film));
        }
    }

    /// A recording of the screen that the recorder shows again.
    pub(super) fn take_unseen(&mut self) -> Option<(Home, MediaFile)> {
        self.unseen.pop()
    }

    /// How many files go up or down now.
    pub(super) fn moving(&self) -> usize {
        let all = self.open.iter().chain(&self.kept);
        all.map(|chat| chat.files.moving()).sum()
    }

    /// Whether the message of this picture is still there, and the picture with it.
    pub(super) fn vouches(&self, picture: &pictures::Shared) -> bool {
        let at = &picture.at;
        self.open.iter().chain(&self.kept).any(|chat| {
            let page = chat.is(&at.group, &at.channel).then(|| chat.state.page());
            let message = page.flatten().and_then(|page| page.message(&picture.id));
            let file = message.and_then(files::Enclosed::of);
            file.as_ref() == Some(&picture.file)
        })
    }

    /// Whether the open conversation was on screen in the last frame.
    pub(super) fn in_view(&self, ctx: &egui::Context) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|chat| still_drawn(ctx, chat.drawn))
    }

    fn closed(&mut self, why: Trouble, now: Instant) {
        self.link.closed(why, now);
        self.ear.closed();
        self.all().for_each(|chat| chat.lost(now));
    }

    fn ask_to_hear(&mut self, now: Instant) {
        let (tx, rx) = oneshot::channel();
        let Some(socket) = self.link.socket() else {
            return;
        };
        match socket.submit(GroupCommand::List, tx) {
            Ok(()) => self.ear = Ear::Asked(rx),
            Err(_) => self.closed(Trouble::Unreachable, now),
        }
    }

    /// Requests go out one at a time: what the user asked for, then reactions
    /// and messages, then what the open conversation needs by itself. The open
    /// conversation comes before the others.
    fn next(&mut self, visible: bool, now: Instant) -> Next {
        if self.all().any(|chat| chat.pending()) || matches!(self.ear, Ear::Asked(_)) {
            return Next::Nothing;
        }
        let chosen = self
            .all()
            .enumerate()
            .find_map(|(index, chat)| Some((index, chat.chosen()?)));
        if let Some((index, request)) = chosen {
            return Next::Send {
                index,
                request,
                asked: true,
            };
        }
        let shown = |chat: &Conversation| {
            chat.access == Access::Writable && matches!(chat.state, State::Ready { .. })
        };
        if visible
            && self.link.is_up()
            && self.ear.wants(now)
            && self.open.as_ref().is_some_and(shown)
        {
            return Next::Listen;
        }
        let own = self.open.as_ref().and_then(|c| c.automatic(visible, now));
        let owed = self
            .all()
            .enumerate()
            .find_map(|(index, chat)| Some((index, chat.owed(now)?)));
        let both = own.map(|own| (0, own)).into_iter().chain(owed);
        let Some((index, (due, request))) = both.min_by_key(|(_, (due, _))| *due) else {
            return Next::Nothing;
        };
        // A lost connection decides when it is tried again.
        let due = self.link.wake().map_or(due, |wake| due.max(wake));
        if due > now {
            return Next::At(due);
        }
        Next::Send {
            index,
            request,
            asked: false,
        }
    }

    fn send(&mut self, index: usize, request: Request, reached: Reach, now: Instant) {
        let Some(chat) = self.all().nth(index) else {
            return;
        };
        match reached {
            Reach::Up => {}
            Reach::Down => return,
            Reach::Nowhere => return chat.unreachable(&request),
        }
        let (tx, rx) = oneshot::channel();
        let Some(command) = chat.begin(request, rx) else {
            return;
        };
        let sent = self
            .link
            .socket()
            .is_some_and(|socket| socket.submit(command, tx).is_ok());
        if !sent {
            self.closed(Trouble::Unreachable, now);
        }
    }
}

impl Ear {
    /// The app's roster says whether the server counts at all.
    fn told(&mut self, counts: bool) {
        match (&self, counts) {
            (Self::Deaf, true) => *self = Self::Off,
            (_, false) => *self = Self::Deaf,
            _ => {}
        }
    }

    fn closed(&mut self) {
        if !matches!(self, Self::Deaf) {
            *self = Self::Off;
        }
    }

    fn wants(&self, now: Instant) -> bool {
        match self {
            Self::Off => true,
            Self::Later(at) => *at <= now,
            Self::Deaf | Self::Asked(_) | Self::On => false,
        }
    }

    /// The list, once it is here.
    fn answered(&mut self, now: Instant) -> Option<Vec<GroupSnapshot>> {
        let Self::Asked(rx) = self else { return None };
        match rx.try_recv() {
            Ok(Ok(GroupReply::Snapshot { groups })) => {
                *self = Self::On;
                Some(groups)
            }
            Err(oneshot::error::TryRecvError::Empty) => None,
            _ => {
                *self = Self::Later(now + readings::SELDOM);
                None
            }
        }
    }
}

/// What [`Chats::next`] decided. The index counts from the open conversation.
enum Next {
    /// Something runs already, or nothing is due. An answer wakes the app.
    Nothing,
    At(Instant),
    /// See [`Ear`].
    Listen,
    Send {
        index: usize,
        request: Request,
        asked: bool,
    },
}

fn newly_blocked(old: &[GroupSnapshot], new: &[GroupSnapshot], id: &str) -> bool {
    let blocked = |groups: &[GroupSnapshot], code: &str| {
        groups
            .iter()
            .filter(|g| g.id == id)
            .flat_map(|g| &g.members)
            .any(|m| m.blocked && m.code == code)
    };
    new.iter()
        .filter(|g| g.id == id)
        .flat_map(|g| &g.members)
        .any(|m| m.blocked && !blocked(old, &m.code))
}

impl Conversation {
    fn new(group: &str, channel: &str, access: Access) -> Self {
        Self {
            access,
            group: group.into(),
            channel: channel.into(),
            editor: Uuid::new_v4(),
            draft: String::new(),
            picking: Default::default(),
            reply: ReplyChoice::Plain,
            outbox: VecDeque::new(),
            reactions: Reactions::default(),
            search: Search::Closed,
            change: Change::Idle,
            emoji: Default::default(),
            keeps: vec![],
            arrivals: Arrivals::Nothing,
            said: None,
            files: files::Files::default(),
            cursor: Cursor::Away,
            news: News::Unknown,
            stop: None,
            asked: None,
            heights: Heights::default(),
            drawn: None,
            tail_seen: None,
            state: State::Initial,
        }
    }

    fn is(&self, group: &str, channel: &str) -> bool {
        self.group == group && self.channel == channel
    }

    /// This message is on the page, however far one has to scroll, or this draft in the message box.
    fn shows(&self, id: &str) -> bool {
        self.state
            .page()
            .is_some_and(|page| page.message(id).is_some())
            || self.files.chose(id)
    }

    fn pending(&self) -> bool {
        matches!(self.state, State::Pending { .. })
    }

    fn unsent(&self) -> bool {
        !self.draft.trim().is_empty() || !self.outbox.is_empty() || self.files.busy()
    }

    /// Something here is the user's own work, or on its way.
    fn holds(&self) -> bool {
        self.unsent()
            || self.pending()
            || self.reactions.next().is_some()
            || !self.change.idle()
            || !matches!(self.reply, ReplyChoice::Plain)
    }

    fn readable(&self, groups: &[GroupSnapshot]) -> bool {
        groups.iter().any(|g| {
            g.id == self.group
                && match self.access {
                    Access::Writable => g.direct.is_none() || super::direct::channel(g).is_some(),
                    Access::Archive => super::direct::archive(g).is_some(),
                }
                && g.channels
                    .iter()
                    .any(|c| c.id == self.channel && c.kind == ChannelKind::Text)
        })
    }

    /// It goes away, without a recording of the screen that is nowhere else.
    fn rescue(&mut self) -> Option<(Home, MediaFile)> {
        let (nonce, file) = self.files.rescue()?;
        Some((self.home(nonce, file.bytes.len()), file))
    }

    /// Where a recording of the screen with this nonce belongs.
    fn home(&self, nonce: String, largest: usize) -> Home {
        Home {
            group: self.group.clone(),
            channel: self.channel.clone(),
            nonce,
            largest,
        }
    }

    /// The user asks again for a conversation the server refused.
    fn reopen(&mut self) {
        if matches!(self.state, State::Denied(_)) {
            self.state = State::Initial;
        }
    }

    fn searching(&self) -> bool {
        self.state
            .page()
            .is_some_and(|page| !matches!(page.filter, Filter::All))
    }

    /// Another conversation is on screen now. Search results were only a look
    /// around.
    fn leave(&mut self) {
        self.close_search();
        if let Some(page) = self.state.page_mut() {
            page.sight = None;
        }
        self.cursor = Cursor::Away;
        self.picking = Default::default();
        self.news = News::Unknown;
        self.stop = None;
        self.asked = None;
        self.said = None;
        self.heights = Heights::default();
        self.drawn = None;
        self.tail_seen = None;
        self.files.leave();
    }

    /// Back on screen.
    fn resume(&mut self, now: Instant) {
        match &mut self.state {
            State::Ready { due, .. } if self.access == Access::Writable => *due = now,
            State::Retry { again, .. } => *again = Again::At(now),
            State::Denied(_) => self.state = State::Initial,
            _ => {}
        }
    }

    /// Nothing a newly blocked person wrote may stay, and the server leaves
    /// it out of the next page. What the user wrote stays.
    fn hide_history(&mut self) {
        if let State::Pending {
            request: Request::Send(_),
            ..
        } = &self.state
        {
            self.undelivered(GroupError::Unavailable);
        }
        self.state = State::Initial;
        // Results and the history behind them can both have their messages.
        self.search = Search::Closed;
        self.reactions = Reactions::default();
        self.said = None;
        self.reply.clear();
        self.tail_seen = None;
        self.files.poll(&self.state);
    }

    /// Closes the top-most thing: the list of people, an open change, the
    /// reply, the search. The cursor goes back to the message box, also when
    /// nothing was open, because egui takes the focus from everything on Esc.
    /// A voice message is gone for good then, so whatever is open beside it
    /// closes first.
    fn escape(&mut self) -> bool {
        let closed = if self.files.has_voice() {
            self.change.escape() || self.escape_search() || self.files.escape_voice()
        } else if self.picking.is_open() {
            self.picking.settle();
            true
        } else if self.change.escape() {
            true
        } else if self.reply.answered().is_some() {
            self.reply.clear();
            true
        } else {
            self.escape_search()
        };
        if closed || self.cursor == Cursor::Here {
            self.cursor = Cursor::Composer;
        }
        closed
    }

    /// False when none is open.
    fn escape_search(&mut self) -> bool {
        let open = self.search.is_open();
        if open {
            self.close_search();
        }
        open
    }

    fn close_search(&mut self) {
        self.show_history();
        self.search = Search::Closed;
    }

    /// Puts the history back in place of search results, and forgets a search
    /// whose results are not here yet.
    fn show_history(&mut self) {
        if matches!(self.asked, Some(Request::Search(..))) {
            self.asked = None;
        }
        let now = Instant::now();
        let results = self.searching();
        let back = self.search.leave();
        self.state = match std::mem::take(&mut self.state) {
            State::Pending {
                request,
                previous,
                hint,
                heard,
                since,
                rx,
            } => {
                let left = match request {
                    Request::Search(..) => true,
                    // What was pressed goes out once more, which changes nothing.
                    Request::Refresh(_) | Request::React(..) => results,
                    _ => false,
                };
                State::Pending {
                    request: if left { Request::Left } else { request },
                    previous: if results { back } else { previous },
                    hint,
                    heard,
                    since,
                    rx,
                }
            }
            State::Ready { .. } | State::Retry { .. } if results => match back {
                Some(page) => State::Ready { page, due: now },
                None => State::Initial,
            },
            State::Retry {
                request: Request::Search(..),
                page,
                ..
            } => page.map_or(State::Initial, |page| State::Ready { page, due: now }),
            other => other,
        };
    }

    /// Hands over the draft and what goes with it. The composer is free again
    /// at once.
    fn post(&mut self) {
        if self.files.has_voice() {
            return self.post_voice();
        }
        let body = tidy(&self.draft);
        if !self.sendable(&body) {
            return;
        }
        self.draft.clear();
        self.follow();
        // The server takes no picture and no text file as an answer, so the words go first then.
        let answers = self.reply.answered().is_some();
        let Some(file) = self.files.chosen() else {
            return self.say(body);
        };
        if matches!(file.contents, files::Contents::Media(_)) {
            self.files.send(body, self.reply.answered().cloned());
            return self.reply.clear();
        }
        if body.is_empty() || !answers {
            return self.files.send(body, None);
        }
        self.say(body);
        self.files.send(String::new(), None);
    }

    /// Hands over the voice message and what it answers. The text waits in the message box.
    fn post_voice(&mut self) {
        if self.sendable("") {
            self.files
                .send(String::new(), self.reply.answered().cloned());
            self.reply.clear();
            self.follow();
        }
    }

    /// Sends a GIF as a message of its own. What is in the message box stays there.
    pub(super) fn post_gif(&mut self, gif: &GifLink) {
        let body = gif.to_string();
        if self.sendable(&body) {
            self.follow();
            self.say(body);
        }
    }

    /// Puts a message on its way, as an answer to the chosen one.
    fn say(&mut self, body: String) {
        self.outbox.push_back(Outgoing {
            nonce: Uuid::new_v4().to_string(),
            body,
            reply: self.reply.answered().cloned(),
            stamp: crate::dates::now().unix_timestamp().unsigned_abs(),
            since: Instant::now(),
            delivery: Delivery::Waiting,
        });
        self.reply.clear();
    }

    /// Goes where a new message will be.
    fn follow(&mut self) {
        self.news.clear();
        self.go_to_latest();
        self.cursor = Cursor::Composer;
    }

    /// Back to the end of the history, where the conversation goes on.
    fn go_to_latest(&mut self) {
        self.close_search();
        if let Some(page) = self.state.page_mut() {
            page.scroll.go_to_end();
        }
    }

    /// The message that the next one answers is still there, or there is none.
    fn answers(&self) -> bool {
        match self.state.page() {
            Some(page) => self.reply.valid_on(page),
            None => self.reply.answered().is_none(),
        }
    }

    fn sendable(&self, body: &str) -> bool {
        let words = || valid(body) && self.answers();
        self.access == Access::Writable
            && !matches!(self.state, State::Denied(_))
            && !self.files.pasting()
            && (words() || (body.is_empty() && self.files.chosen().is_some()))
    }

    fn undelivered(&mut self, error: GroupError) {
        if let Some(message) = self.outbox.front_mut() {
            message.delivery = Delivery::Failed(error);
        }
    }

    /// The first message, if it failed.
    fn failed(&self) -> Option<(&Outgoing, GroupError)> {
        let message = self.outbox.front()?;
        match message.delivery {
            Delivery::Failed(error) => Some((message, error)),
            Delivery::Waiting => None,
        }
    }

    fn resend(&mut self) {
        if let Some(message) = self.outbox.front_mut() {
            message.delivery = Delivery::Waiting;
        }
    }

    fn discard(&mut self) -> Option<Outgoing> {
        self.failed()?;
        self.outbox.pop_front()
    }

    /// Takes a failed message back into the composer, above what is there.
    fn recall(&mut self) {
        let Some(message) = self.discard() else {
            return;
        };
        self.put_back(&message.body, message.reply);
    }

    /// Text that did not go out comes back above what was written since, and what it answered with
    /// it, unless there is another answer by now.
    fn put_back(&mut self, text: &str, answered: Option<Answered>) {
        if let (ReplyChoice::Plain, Some(answered)) = (&self.reply, answered) {
            self.reply = ReplyChoice::Replying(answered);
        }
        if self.draft.is_empty() {
            self.draft = text.into();
        } else if !text.is_empty() {
            self.draft = format!("{text}\n{}", self.draft);
        }
        self.cursor = Cursor::Composer;
    }

    /// The next reaction, once this connection has brought the page. Then the
    /// server is known to know it.
    fn reaction(&mut self) -> Option<Request> {
        let State::Ready { page, .. } = &self.state else {
            return None;
        };
        while let Some(wish) = self.reactions.next().filter(|_| !page.readings.is_lost()) {
            let id = wish.message.clone();
            match page.message(&id) {
                Some(message) if !reactions::known(message, &wish.emoji) => {
                    let wish = wish.clone();
                    self.reactions.refused(&wish, GroupError::Invalid);
                }
                // It was in the results of a search that is closed now.
                None if page.messages.iter().all(reactions::few) => self.reactions.forget(&id),
                _ => return Some(page.react(wish.clone())),
            }
        }
        None
    }

    /// The page that a reaction waits for, see [`Self::reaction`]. It is read
    /// also when nobody looks at it any more.
    fn owed(&self, now: Instant) -> Option<(Instant, Request)> {
        let readings = &self.state.page()?.readings;
        let waits = readings.is_lost() && self.reactions.next().is_some();
        waits.then(|| (readings.rest().unwrap_or(now), Request::Refresh(None)))
    }

    /// What the user asked for: something on the page, a reaction, or the next
    /// message.
    fn chosen(&mut self) -> Option<Request> {
        if let Some(request) = self.asked.take().or_else(|| self.reaction()) {
            return Some(request);
        }
        let next = self.outbox.front()?;
        (next.delivery == Delivery::Waiting).then(|| Request::Send(next.nonce.clone()))
    }

    /// What this conversation reads by itself, and when. Only one on screen
    /// stays up to date.
    fn automatic(&self, visible: bool, now: Instant) -> Option<(Instant, Request)> {
        match &self.state {
            State::Initial => Some((now, Request::Read(None))),
            State::Ready { page, due } if visible && self.access == Access::Writable => {
                match page.old(*due <= now) {
                    Some(part) => {
                        let rest = page.readings.rest().filter(|_| *due > now);
                        Some((rest.unwrap_or(now), Request::Refresh(part)))
                    }
                    None => Some((*due, Request::Refresh(None))),
                }
            }
            State::Retry {
                request,
                again: Again::At(at),
                ..
            } if visible => Some((*at, request.clone())),
            _ => None,
        }
    }

    /// An answer is still to come, so a lost connection matters here.
    fn waits(&self) -> bool {
        self.pending() || self.automatic(true, Instant::now()).is_some()
    }

    fn drive_files(&mut self, ctx: &egui::Context, wire: &Wire, now: Instant) {
        let stored = self.files.poll(&self.state);
        if stored && let State::Ready { due, .. } = &mut self.state {
            // It is in the history now.
            *due = now;
        }
        if self.files.drive_voice(ctx, &wire.store.settings.audio) {
            // The message box is back now, with its text and the focus.
            ignore_second_press(ctx);
            self.post();
        }
        self.files
            .start(ctx, wire.runtime, || wire.files(&self.group, &self.channel));
    }

    fn auto_mark(&self, focused: bool, bottom_visible: bool) -> Option<Request> {
        match &self.state {
            State::Ready { page, .. }
                if self.access == Access::Writable
                    && matches!(page.auto_mark, AutoMark::Allowed)
                    && self.news != News::Looking
                    && focused
                    && bottom_visible
                    && self.change.idle() =>
            {
                page.mark(false)
            }
            _ => None,
        }
    }

    /// Marks everything read, also what is not on the page.
    fn mark_all(&self, channel: &GroupChannel) -> Option<Request> {
        if self.access != Access::Writable {
            return None;
        }
        let more = channel.unread.unwrap_or_default() > 0;
        self.state.page()?.mark(more)
    }

    /// Reads and messages may follow a failed read. Everything else needs a
    /// page the server has just confirmed.
    fn may_begin(&self, request: &Request) -> bool {
        match &self.state {
            State::Ready { .. } => true,
            State::Initial => matches!(request, Request::Read(None) | Request::Send(_)),
            State::Retry {
                request: saved,
                page,
                ..
            } => {
                saved == request
                    || match request {
                        Request::Read(None) | Request::Send(_) => true,
                        Request::Refresh(_) | Request::Read(_) | Request::Search(..) => {
                            page.is_some()
                        }
                        _ => false,
                    }
            }
            State::Pending { .. } | State::Denied(_) => false,
        }
    }

    fn begin(&mut self, request: Request, rx: oneshot::Receiver<Reply>) -> Option<GroupCommand> {
        if self.access == Access::Archive
            && !matches!(request, Request::Read(_) | Request::Search(..))
        {
            return None;
        }
        if !self.may_begin(&request) {
            return None;
        }
        // Send the same wire query as navigation, but keep Refresh in
        // Pending so the matching reply preserves the reader's position.
        let refresh;
        let query = if let Request::Refresh(before) = &request {
            let page = self.state.page()?;
            refresh = page.fetch(before.clone().or_else(|| page.before.clone()));
            &refresh
        } else {
            &request
        };
        let group_id = self.group.clone();
        let channel_id = self.channel.clone();
        let command = match query {
            Request::React(wish, before) => {
                let page = self.state.page()?;
                let query = match &page.filter {
                    Filter::All => None,
                    Filter::Matching(term) => Some(term.clone()),
                };
                let before = before.clone().or_else(|| page.before.clone());
                match page.message(&wish.message) {
                    Some(message) if reactions::few(message) => GroupCommand::SetReaction {
                        group_id,
                        channel_id,
                        message_id: wish.message.clone(),
                        revision: message.revision?,
                        reaction: reactions::word(&wish.emoji)?,
                        active: wish.active,
                        before,
                        query,
                    },
                    _ => GroupCommand::React {
                        group_id,
                        channel_id,
                        message_id: wish.message.clone(),
                        emoji: wish.emoji.clone(),
                        active: wish.active,
                        before,
                        query,
                    },
                }
            }
            Request::Apply(target) => {
                let State::Ready { page, .. } = &self.state else {
                    return None;
                };
                self.change
                    .submit(target, &group_id, &channel_id, &page.messages)?
            }
            Request::Mark(through) if self.state.page()?.mark(true).as_ref() == Some(&request) => {
                GroupCommand::MarkRead {
                    group_id,
                    channel_id,
                    through: through.clone(),
                }
            }
            Request::Search(query, before)
                if !query.trim().is_empty()
                    && query.chars().count() <= 128
                    && !query.chars().any(char::is_control) =>
            {
                GroupCommand::SearchMessages {
                    group_id,
                    channel_id,
                    query: query.clone(),
                    before: before.clone(),
                }
            }
            Request::Read(before) => GroupCommand::History {
                group_id,
                channel_id,
                before: before.clone(),
            },
            Request::Send(nonce) => {
                let message = self
                    .outbox
                    .front()
                    .filter(|m| m.nonce == *nonce && m.delivery == Delivery::Waiting)?;
                GroupCommand::PostMessage {
                    reply_to: message.reply.as_ref().map(|reply| reply.target.clone()),
                    group_id,
                    channel_id,
                    body: message.body.clone(),
                    nonce: nonce.clone(),
                }
            }
            _ => return None,
        };
        let timed = matches!(request, Request::Refresh(_));
        let previous = match std::mem::take(&mut self.state) {
            State::Ready { mut page, due } => {
                if timed && due <= Instant::now() {
                    page.readings.expire();
                }
                Some(page)
            }
            State::Retry { page, .. } => page,
            _ => None,
        };
        self.state = State::Pending {
            request,
            previous,
            hint: RefreshHint::None,
            heard: None,
            since: Instant::now(),
            rx,
        };
        Some(command)
    }

    /// True when the server has answered, even with a no.
    fn take_reply(&mut self, now: Instant) -> bool {
        let State::Pending { rx, .. } = &mut self.state else {
            return false;
        };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(oneshot::error::TryRecvError::Closed) => Err(GroupError::Unavailable),
            Err(oneshot::error::TryRecvError::Empty) => return false,
        };
        let answered = !matches!(reply, Err(GroupError::Unavailable));
        self.finish(reply, now);
        answered
    }

    /// A roster has come over the connection that also brings the pages.
    fn heard(&mut self, number: u32) {
        if let State::Pending { heard, .. } = &mut self.state {
            *heard = Some(number);
        } else if let Some(page) = self.state.page_mut() {
            page.readings.heard(number);
        }
    }

    /// The connection is gone. The page stays, and is read again as soon as
    /// there is a new one.
    fn lost(&mut self, now: Instant) {
        if self.pending() {
            self.finish(Err(GroupError::Unavailable), now);
        }
        for page in self.state.page_mut().into_iter().chain(self.search.back()) {
            page.readings.lost();
        }
        match &mut self.state {
            State::Ready { due, .. } => *due = now,
            State::Retry {
                again: Again::At(at),
                ..
            } => *at = now,
            _ => {}
        }
    }

    /// There is no server to ask. Only a message has to say so. The banner
    /// above explains the rest.
    fn unreachable(&mut self, request: &Request) {
        if matches!(request, Request::Send(_)) {
            self.undelivered(GroupError::Unavailable);
        }
    }

    fn finish(&mut self, reply: Reply, now: Instant) {
        if !self.pending() {
            return;
        }
        let State::Pending {
            request,
            previous,
            hint,
            heard,
            ..
        } = std::mem::take(&mut self.state)
        else {
            unreachable!()
        };
        let (before, expected) = match &request {
            Request::Read(before) | Request::Search(_, before) => (before.clone(), None),
            Request::Refresh(_) | Request::React(..) => {
                (previous.as_ref().and_then(|page| page.before.clone()), None)
            }
            Request::Mark(_) | Request::Apply(_) | Request::Left => (None, None),
            Request::Send(nonce) => (None, Some(nonce)),
        };
        let results = previous
            .as_ref()
            .is_some_and(|page| !matches!(page.filter, Filter::All));
        self.state = match reply {
            reply if request == Request::Left && !matches!(reply, Err(GroupError::Forbidden)) => {
                previous.map_or(State::Initial, |page| State::Ready { page, due: now })
            }
            Ok(GroupReply::Messages {
                group_id,
                channel_id,
                messages,
                has_older,
                activity,
                ack,
            }) if group_id == self.group
                && channel_id == self.channel
                && expected == ack.as_ref() =>
            {
                if ack.is_some() {
                    self.outbox.pop_front();
                }
                if let Request::React(wish, _) = &request {
                    self.reactions.confirmed(wish);
                }
                let part = matches!(
                    &request,
                    Request::Refresh(Some(_)) | Request::React(_, Some(_))
                );
                let mut page = Page {
                    filter: match &request {
                        Request::Refresh(_) | Request::React(..) => previous
                            .as_ref()
                            .expect("refresh requires a page")
                            .filter
                            .clone(),
                        Request::Search(term, _) => Filter::Matching(term.clone()),
                        _ => Filter::All,
                    },
                    readings: Readings::of(&messages, !part, activity),
                    messages,
                    has_older,
                    before,
                    ..Page::default()
                };
                let saved = self.change.saved();
                let mut due = now + page.readings.every();
                let previous = match (&request, previous) {
                    (Request::Search(term, None), Some(old)) => self.search.found(term, old),
                    (Request::Apply(target), Some(shown)) if results => {
                        page = self.changed_in_results((target, saved), page, shown);
                        // The server has the last word on what still matches.
                        due = now;
                        None
                    }
                    (_, previous) => previous,
                };
                if let Some(previous) = previous {
                    page.merge(previous, &request);
                }
                self.change.reconcile(&page.messages);
                // A malformed mark reply must not drive an automatic write loop.
                if matches!(request, Request::Mark(_))
                    && page.mark(false).as_ref() == Some(&request)
                {
                    State::Retry {
                        request: Request::Read(None),
                        error: GroupError::Conflict,
                        page: Some(page),
                        again: Again::WhenAsked,
                    }
                } else {
                    if hint.needs_read(&page) {
                        page.readings.more();
                        due = now;
                    }
                    State::Ready { page, due }
                }
            }
            // Often sent without the user asking, so it must not take the
            // history away. Its message may just have been deleted.
            Err(
                GroupError::Unavailable
                | GroupError::RateLimited
                | GroupError::Conflict
                | GroupError::NotFound,
            ) if matches!(request, Request::Mark(_)) && previous.is_some() => State::Ready {
                page: Page {
                    auto_mark: AutoMark::Paused,
                    ..previous.expect("checked above")
                },
                due: now + REFRESH,
            },
            // The message says it. What is on screen can be wrong now.
            Err(error)
                if matches!(request, Request::React(..)) && error != GroupError::Forbidden =>
            {
                let mut page = previous.expect("a reaction requires a page");
                if let Request::React(wish, _) = &request {
                    self.reactions.refused(wish, error);
                }
                page.readings.expire();
                if super::worth_retrying(error) {
                    page.readings.refused(now);
                }
                let due = now + page.readings.every();
                State::Ready { page, due }
            }
            // Nobody may read the message any more that this part ends at, and
            // so perhaps none before it.
            Err(GroupError::Conflict | GroupError::NotFound)
                if matches!(&request, Request::Refresh(Some(_))) && previous.is_some() =>
            {
                let mut page = previous.expect("checked above");
                if let Request::Refresh(Some(before)) = &request {
                    page.cut(before);
                }
                State::Ready { page, due: now }
            }
            // The message it answers, changes or hangs from is not what the
            // page shows. The latest page has the truth.
            Err(error @ (GroupError::Conflict | GroupError::NotFound))
                if self.access == Access::Writable
                    && (before.is_some()
                        || !matches!(
                            request,
                            Request::Refresh(_) | Request::Read(_) | Request::Search(..)
                        )) =>
            {
                if matches!(request, Request::Send(_)) {
                    self.undelivered(error);
                }
                if matches!(request, Request::Apply(_)) && error == GroupError::Conflict {
                    self.change.outdated();
                }
                self.change.interrupted();
                State::Retry {
                    request: if results {
                        Request::Refresh(None)
                    } else {
                        Request::Read(None)
                    },
                    error,
                    page: previous,
                    again: Again::At(now),
                }
            }
            // The text matters more than the reason. Only a refusal, which
            // closes the conversation, takes it away.
            Err(error) if matches!(request, Request::Send(_)) && error != GroupError::Forbidden => {
                self.undelivered(error);
                match previous {
                    Some(page) => State::Ready { page, due: now },
                    None => State::Initial,
                }
            }
            Err(GroupError::Unavailable | GroupError::RateLimited)
                if self.access == Access::Writable && matches!(request, Request::Refresh(_)) =>
            {
                let mut page = previous.expect("refresh requires a page");
                page.readings.refused(now);
                State::Ready {
                    page,
                    due: now + REFRESH,
                }
            }
            Err(error)
                if match request {
                    Request::Apply(_) => error != GroupError::Forbidden,
                    _ => super::worth_retrying(error),
                } =>
            {
                self.change.interrupted();
                State::Retry {
                    // A write is never repeated. Reload the page it was made
                    // on, so an edit can go on there.
                    request: match request {
                        Request::Apply(_) => Request::Refresh(None),
                        other => other,
                    },
                    error,
                    page: previous,
                    again: Again::At(now + REFRESH),
                }
            }
            other => {
                self.change.cancel();
                self.draft.clear();
                self.outbox.clear();
                self.reactions = Reactions::default();
                self.reply.clear();
                self.search = Search::Closed;
                State::Denied(other.err().unwrap_or(GroupError::Invalid))
            }
        };
        // It may have come after the server answered, or before.
        if let Some(number) = heard {
            self.heard(number);
        }
    }

    /// The user edited one of the search results, or deleted it when there is
    /// no text. The server answers with the end of the history, which belongs
    /// to the page behind them. The results stay.
    fn changed_in_results(
        &mut self,
        (target, text): (&Target, Option<String>),
        mut latest: Page,
        mut results: Page,
    ) -> Page {
        results.messages.retain_mut(|message| {
            if !target.matches(message) {
                return true;
            }
            message.revision = message.revision.map(|revision| revision + 1);
            text.clone().map(|text| message.body = text).is_some()
        });
        if let Some(back) = self.search.back() {
            latest.merge(std::mem::take(back), &Request::Refresh(None));
            *back = latest;
        }
        results
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{names::Names, theme::Palette};
    use clarity_protocol::{
        DirectConversation, DirectState, GroupChannel, GroupMember, GroupRole, NotificationMode,
    };

    /// What "me" sees of the first channel of this group.
    pub(super) fn with_here<R>(group: &GroupSnapshot, run: impl FnOnce(view::Here) -> R) -> R {
        with_pictures(group, &pictures::Pictures::default(), run)
    }

    pub(super) fn with_pictures<R>(
        group: &GroupSnapshot,
        pictures: &pictures::Pictures,
        run: impl FnOnce(view::Here) -> R,
    ) -> R {
        let contacts = clarity_identity::Contacts::default();
        run(view::Here {
            pal: &Palette::clarity(),
            names: Names::new(&contacts, std::slice::from_ref(group)),
            me: "me",
            server: "https://clarity.example",
            group,
            channel: &group.channels[0],
            offline: false,
            hand: &AtHand::of(&clarity_identity::Settings::default()),
            offers: files::Offers::default(),
            filming: false,
            playing: &Playing::default(),
            in_call: false,
            pictures,
            gifs: None,
        })
    }

    pub(super) fn reply(ack: Option<&str>) -> Reply {
        Ok(GroupReply::Messages {
            group_id: "group".into(),
            channel_id: "text".into(),
            messages: vec![ChannelMessage {
                attachment: None,
                media: None,
                reactions: Some(vec![]),
                emoji_reactions: None,
                reply: None,
                id: "old".into(),
                author: "test".into(),
                body: "hello".into(),
                sent_at: 42,
                unread: Some(false),
                revision: Some(0),
                mentioned: Some(false),
            }],
            activity: None,
            ack: ack.map(str::to_owned),
            has_older: true,
        })
    }

    /// The reply with its messages changed.
    pub(super) fn answer(
        ack: Option<&str>,
        change: impl FnOnce(&mut Vec<ChannelMessage>),
    ) -> Reply {
        let mut reply = reply(ack);
        let Ok(GroupReply::Messages { messages, .. }) = &mut reply else {
            unreachable!()
        };
        change(messages);
        reply
    }

    /// Starts a request, and lets the test answer it.
    pub(super) fn begin(c: &mut Conversation, request: Request) -> Option<GroupCommand> {
        c.begin(request, oneshot::channel().1)
    }

    pub(super) fn wish(message: &str, emoji: &str, active: bool) -> Wish {
        Wish {
            message: message.into(),
            emoji: emoji.into(),
            active,
        }
    }

    pub(super) fn by(emoji: &str, people: &[&str]) -> clarity_protocol::EmojiReaction {
        clarity_protocol::EmojiReaction {
            emoji: emoji.into(),
            by: people.iter().map(|code| (*code).into()).collect(),
        }
    }

    pub(super) fn open() -> Conversation {
        let mut c = Conversation::new("group", "text", Access::Writable);
        assert!(matches!(
            begin(&mut c, Request::Read(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), Instant::now());
        c
    }

    pub(super) fn page(c: &mut Conversation) -> &mut Page {
        c.state.page_mut().expect("a page")
    }

    /// Sends the draft. Returns its ID and the command that carries it.
    pub(super) fn post(c: &mut Conversation) -> (String, GroupCommand) {
        c.post();
        assert!(c.draft.is_empty());
        let request = c.chosen().expect("a message to send");
        let Request::Send(nonce) = &request else {
            panic!("the message goes first")
        };
        let nonce = nonce.clone();
        (nonce, begin(c, request).unwrap())
    }

    fn unsent(c: &Conversation) -> Vec<(&str, Delivery)> {
        c.outbox
            .iter()
            .map(|m| (m.body.as_str(), m.delivery))
            .collect()
    }

    fn chats(open: Conversation) -> Chats {
        Chats {
            open: Some(open),
            ..Default::default()
        }
    }

    fn roster(unread: u32, mode: NotificationMode) -> Vec<GroupSnapshot> {
        vec![GroupSnapshot {
            id: "group".into(),
            name: "channel".into(),
            direct: None,
            voice_enabled: None,
            media: None,
            show_voice: None,
            show_presence: false,
            bans: vec![],
            ban_names: None,
            invites: vec![],
            gifs: None,
            members: vec![],
            channels: vec![GroupChannel {
                id: "text".into(),
                name: "chat".into(),
                kind: ChannelKind::Text,
                unread: Some(unread),
                mentions: Some(1),
                alert_revision: None,
                activity: None,
                notification_mode: Some(mode),
            }],
        }]
    }

    pub(super) fn counts(unread: u32) -> Vec<GroupSnapshot> {
        roster(unread, NotificationMode::All)
    }

    pub(super) fn archived(unread: u32) -> Vec<GroupSnapshot> {
        let mut groups = counts(unread);
        groups[0].direct = Some(DirectConversation {
            peer: "friend".into(),
            name: None,
            state: DirectState::Archived,
            ended_at: Some(1),
        });
        groups
    }

    /// When the open conversation reads next by itself.
    fn due(c: &Conversation, now: Instant) -> Option<Instant> {
        c.automatic(true, now).map(|(due, _)| due)
    }

    // Places and drafts.

    #[test]
    fn leaving_a_conversation_keeps_its_draft_and_opening_it_again_changes_nothing() {
        let mut chats = Chats::default();
        chats.open("group", "general", Access::Writable);
        let c = chats.open.as_mut().unwrap();
        c.draft = "in progress".into();
        let editor = c.editor;
        chats.open("group", "general", Access::Writable);
        assert_eq!(chats.open.as_ref().unwrap().editor, editor);
        chats.open("group", "other", Access::Writable);
        let c = chats.open.as_ref().unwrap();
        assert!(c.editor != editor && c.draft.is_empty() && c.channel == "other");
        assert!(chats.has_draft("group", "general"));
        assert!(!chats.has_draft("group", "other"));
        chats.open("group", "general", Access::Writable);
        let c = chats.open.as_ref().unwrap();
        assert!(c.editor == editor && c.draft == "in progress");
        assert!(chats.showing("group", "general") && !chats.showing("group", "other"));
    }

    #[test]
    fn a_conversation_left_behind_keeps_reply_edit_and_page_but_not_its_search() {
        let now = Instant::now();
        let mut c = open();
        let message = page(&mut c).messages[0].clone();
        c.reply.select(&message);
        c.change = Change::editing(&message, "half done");
        let mut chats = chats(c);
        chats.open("group", "other", Access::Writable);
        chats.open("group", "text", Access::Writable);
        let c = chats.open.as_mut().unwrap();
        assert!(c.reply.target().is_some());
        assert!(matches!(&c.change, Change::Editing { body, .. } if body == "half done"));
        // The page is there at once, and is read again.
        assert!(c.state.page().is_some());
        assert!(due(c, now).unwrap() <= Instant::now());

        c.change.cancel();
        search(c);
        chats.open("group", "other", Access::Writable);
        assert!(!chats.kept.iter().any(|left| left.search.is_open()));
        chats.open("group", "text", Access::Writable);
        let c = chats.open.as_mut().unwrap();
        assert!(!c.searching());
        assert_eq!(page(c).messages[0].id, "old");
        assert_eq!(c.cursor, Cursor::Away);
    }

    #[test]
    fn only_conversations_with_something_of_the_users_are_kept_without_limit() {
        let mut chats = Chats::default();
        for i in 0..3 * KEPT {
            chats.open("group", &format!("written {i}"), Access::Writable);
            chats.open.as_mut().unwrap().draft = "text".into();
            chats.open("group", &format!("read {i}"), Access::Writable);
        }
        chats.open("group", "last", Access::Writable);
        assert_eq!(chats.kept.len(), 3 * KEPT + KEPT);
        assert!((0..3 * KEPT).all(|i| chats.has_draft("group", &format!("written {i}"))));
        // The newest are the ones that stay.
        let newest = format!("read {}", 3 * KEPT - 1);
        assert!(chats.kept.iter().any(|c| c.channel == newest));
        assert!(!chats.kept.iter().any(|c| c.channel == "read 0"));
    }

    /// A clip of the message "old", which is from the 42nd second.
    fn clip() -> playing::Origin {
        playing::Origin {
            group: "group".into(),
            channel: "text".into(),
            id: "old".into(),
            sent_at: Some(42),
        }
    }

    #[test]
    fn a_clip_plays_on_until_its_message_is_known_to_be_gone() {
        let mut c = open();
        page(&mut c).messages[0].media = Some(Media::Available {
            kind: clarity_protocol::MediaKind::Voice,
            name: "Voice message.webm".into(),
            size: 5,
            milliseconds: 1_000,
            width: None,
            height: None,
            waveform: None,
            poster: false,
            expires_at: 1,
        });
        let mut chats = chats(c);
        assert!(chats.keeps(&clip(), false));
        // So many came that the page begins after it.
        let shown = |chats: &mut Chats, id: &str, sent_at, has_older| {
            let page = page(chats.open.as_mut().unwrap());
            page.messages[0].id = id.into();
            page.messages[0].sent_at = sent_at;
            page.has_older = has_older;
        };
        shown(&mut chats, "later", 90, true);
        assert!(chats.keeps(&clip(), true));
        assert!(!chats.keeps(&clip(), false), "nobody finds that one");
        // Neither a page that is read anew nor another conversation says anything about it.
        let state = std::mem::take(&mut chats.open.as_mut().unwrap().state);
        assert!(chats.keeps(&clip(), true));
        chats.open.as_mut().unwrap().state = state;
        // It is not where it was, so it is deleted.
        shown(&mut chats, "before", 41, true);
        assert!(!chats.keeps(&clip(), true));
        shown(&mut chats, "later", 90, false);
        assert!(!chats.keeps(&clip(), true));
        shown(&mut chats, "old", 42, true);
        assert!(chats.keeps(&clip(), true));
        page(chats.open.as_mut().unwrap()).messages[0].media = Some(Media::Expired);
        assert!(!chats.keeps(&clip(), true));
        chats.open.as_mut().unwrap().state = State::Denied(GroupError::Forbidden);
        assert!(!chats.keeps(&clip(), true));
        chats.open = None;
        assert!(chats.keeps(&clip(), true));
    }

    #[test]
    fn escape_closes_the_edit_then_the_reply_then_the_search() {
        let mut c = open();
        let message = page(&mut c).messages[0].clone();
        search(&mut c);
        c.reply.select(&message);
        c.change = Change::editing(&message, "half done");
        assert!(c.escape());
        assert!(c.change.idle() && c.reply.target().is_some());
        // Esc takes the cursor out of a field, so it has to go somewhere.
        assert_eq!(c.cursor, Cursor::Composer);
        assert!(c.escape());
        assert!(c.reply.target().is_none() && c.searching());
        assert!(c.escape());
        // The history is back at once, without asking the server for it.
        assert!(!c.search.is_open() && !c.searching() && c.chosen().is_none());
        assert_eq!(page(&mut c).messages[0].id, "old");
        // Nothing is open now, and only somebody who is here gets the cursor.
        for (before, after) in [
            (Cursor::Here, Cursor::Composer),
            (Cursor::Away, Cursor::Away),
        ] {
            c.cursor = before;
            assert!(!c.escape());
            assert_eq!(c.cursor, after);
        }
    }

    #[test]
    fn a_field_takes_the_cursor_once_and_only_when_it_is_meant() {
        const FIELDS: [Cursor; 3] = [Cursor::Composer, Cursor::Search, Cursor::Edit];
        for field in FIELDS {
            let mut cursor = field;
            for other in FIELDS.into_iter().filter(|other| *other != field) {
                assert!(!cursor.arrives(other) && cursor == field);
            }
            assert!(cursor.arrives(field) && cursor == Cursor::Here);
            assert!(!cursor.arrives(field) && cursor == Cursor::Here);
        }
        let mut away = Cursor::Away;
        assert!(!FIELDS.into_iter().any(|field| away.arrives(field)));
        // Coming to one conversation says nothing about another.
        let mut chats = chats(open());
        chats.arrive("elsewhere");
        assert_eq!(chats.open.as_ref().unwrap().cursor, Cursor::Away);
        chats.arrive("group");
        assert_eq!(chats.open.as_ref().unwrap().cursor, Cursor::Composer);
        chats.open("group", "other", Access::Writable);
        assert_eq!(chats.open.as_ref().unwrap().cursor, Cursor::Away);
        assert_eq!(chats.kept[0].cursor, Cursor::Away);
    }

    /// A page of four, of which the last `new` are new.
    fn fresh(new: usize, has_older: bool) -> Page {
        let messages = answer(None, |messages| {
            let one = messages[0].clone();
            *messages = (0..4)
                .map(|i| ChannelMessage {
                    id: i.to_string(),
                    unread: Some(i + new >= 4),
                    ..one.clone()
                })
                .collect();
        });
        let Ok(GroupReply::Messages { messages, .. }) = messages else {
            unreachable!()
        };
        Page {
            messages,
            has_older,
            ..Default::default()
        }
    }

    #[test]
    fn the_line_above_new_messages_stays_until_others_come_or_the_user_writes() {
        let mut news = News::Unknown;
        news.follow(&fresh(0, true), false);
        assert_eq!(news, News::Nothing);
        // Nobody has seen anything yet, whatever is on screen.
        for watched in [true, false] {
            news = News::Unknown;
            news.follow(&fresh(2, true), watched);
            let missed = Some(("2", "2 new messages".to_owned()));
            assert_eq!(news.missed(), missed);
        }
        news.sighted();
        assert_eq!(news, News::Seen("2".into()));
        assert!(news.above("2") && !news.above("3"));
        // They are read by now, and the line is still where the user finds it.
        news.follow(&fresh(0, true), false);
        assert!(news.above("2"));
        // The next one arrives before the eyes of the user.
        news.follow(&fresh(1, true), true);
        assert!(news.above("2"));
        news.follow(&fresh(1, true), false);
        assert_eq!(news.missed(), Some(("3", "1 new message".to_owned())));
        news.clear();
        news.sighted();
        assert_eq!(news, News::Nothing);

        let mut chats = chats(open());
        let c = chats.open.as_mut().unwrap();
        c.news.follow(&fresh(1, true), false);
        c.draft = "hello".into();
        c.post();
        assert_eq!(c.news, News::Nothing);
        chats.open("group", "other", Access::Writable);
        assert_eq!(chats.kept[0].news, News::Unknown);
    }

    #[test]
    fn a_page_that_is_all_new_waits_for_the_ones_before_it() {
        let mut news = News::Unknown;
        news.follow(&fresh(4, false), false);
        assert!(news.above("0"), "nothing is before it");
        news = News::Unknown;
        news.follow(&fresh(4, true), false);
        assert_eq!(news, News::Looking);
        // The page that was read for it also counts when somebody watches.
        news.follow(&fresh(3, true), true);
        assert_eq!(news.missed(), Some(("1", "3 new messages".to_owned())));
        // Somebody else can have marked them on another device meanwhile.
        news = News::Looking;
        news.follow(&fresh(0, true), true);
        assert_eq!(news, News::Nothing);
    }

    #[test]
    fn with_too_many_new_messages_to_find_the_first_one_it_says_that_there_are_more() {
        let after = |messages: usize, has_older| {
            let mut page = fresh(4, has_older);
            let four = page.messages.clone();
            page.messages = four.into_iter().cycle().take(messages).collect();
            let mut news = News::Unknown;
            news.follow(&page, false);
            news
        };
        // Pages of 30, as the server sends them.
        for messages in (30..News::FAR).step_by(30) {
            assert_eq!(after(messages, true), News::Looking);
        }
        let missed = |news: News| news.missed().map(|(_, words)| words);
        let all = after(News::FAR, false);
        assert_eq!(missed(all).as_deref(), Some("300 new messages"));
        let more = after(News::FAR, true);
        assert_eq!(missed(more).as_deref(), Some("More than 300 new messages"));
    }

    #[test]
    fn nothing_marks_itself_read_before_the_first_new_message_is_known() {
        let mut c = open();
        page(&mut c).messages[0].unread = Some(true);
        assert!(c.auto_mark(true, true).is_some());
        c.news = News::Looking;
        assert!(c.auto_mark(true, true).is_none());
        // The user can always say so.
        assert!(c.mark_all(&counts(1)[0].channels[0]).is_some());
    }

    // Searches, with the history behind them.

    /// Results for "hello" are on screen: one message that the history does
    /// not have, and one that it has.
    fn search(c: &mut Conversation) {
        c.search.open();
        begin(c, Request::Search("hello".into(), None)).unwrap();
        c.finish(hits(), Instant::now());
        assert!(c.searching());
    }

    fn hits() -> Reply {
        answer(None, |messages| {
            let mut early = messages[0].clone();
            early.id = "early".into();
            messages.insert(0, early);
        })
    }

    fn ids(c: &Conversation) -> Vec<&str> {
        let page = c.state.page().expect("a page");
        page.messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn closing_a_search_brings_back_the_history_whatever_was_going_on() {
        let now = Instant::now();
        let again = || Request::Search("hello".into(), None);
        // Nothing runs.
        let mut c = open();
        search(&mut c);
        c.close_search();
        assert!(matches!(c.state, State::Ready { .. }));
        assert_eq!(ids(&c), ["old"]);
        // The results could not be read again, or the first ones not at all.
        for shown in [true, false] {
            let mut c = open();
            if shown {
                search(&mut c);
            }
            begin(&mut c, again()).unwrap();
            c.finish(Err(GroupError::RateLimited), now);
            assert!(matches!(c.state, State::Retry { .. }));
            c.close_search();
            assert!(matches!(c.state, State::Ready { .. }));
            assert_eq!(ids(&c), ["old"]);
        }
        // The search was asked for, and has not even left.
        let mut c = open();
        c.asked = Some(again());
        c.close_search();
        assert!(c.chosen().is_none());
        // Without a page there is nothing to go back to.
        let mut c = Conversation::new("group", "text", Access::Writable);
        c.close_search();
        assert!(matches!(c.state, State::Initial));
    }

    #[test]
    fn an_answer_for_a_closed_search_changes_nothing() {
        let now = Instant::now();
        let like = Request::React(wish("old", "👍", true), None);
        for request in [
            Request::Search("hello".into(), None),
            Request::Search("hello".into(), Some("early".into())),
            Request::Refresh(None),
            like,
        ] {
            for reply in [
                hits(),
                Err(GroupError::Unavailable),
                Err(GroupError::NotFound),
            ] {
                let mut c = open();
                search(&mut c);
                begin(&mut c, request.clone()).unwrap();
                c.close_search();
                // The history is on screen while the answer is still on its way.
                assert_eq!(ids(&c), ["old"]);
                assert!(c.pending());
                c.finish(reply, now);
                assert_eq!(ids(&c), ["old"]);
                assert!(!c.searching() && !c.search.is_open());
                assert_eq!(due(&c, now), Some(now));
            }
        }
        // The first search, before there were any results.
        let mut c = open();
        c.search.open();
        begin(&mut c, Request::Search("hello".into(), None)).unwrap();
        c.close_search();
        c.finish(hits(), now);
        assert_eq!(ids(&c), ["old"]);
        // A refusal is about the conversation, not about the search.
        let mut c = open();
        begin(&mut c, Request::Search("hello".into(), None)).unwrap();
        c.close_search();
        c.finish(Err(GroupError::Forbidden), now);
        assert!(matches!(c.state, State::Denied(GroupError::Forbidden)));
    }

    #[test]
    fn closing_a_search_leaves_a_message_or_change_on_its_way_alone() {
        let now = Instant::now();
        let mut c = open();
        search(&mut c);
        c.draft = "sent from the results".into();
        let (nonce, _) = post(&mut c);
        // Sending closed the search already.
        assert_eq!(ids(&c), ["old"]);
        c.finish(reply(Some(&nonce)), now);
        assert!(c.outbox.is_empty() && !c.searching());

        let mut c = open();
        search(&mut c);
        let message = page(&mut c).messages[1].clone();
        c.change = Change::editing(&message, "hello again");
        let apply = Request::Apply(c.change.target().unwrap().clone());
        begin(&mut c, apply).unwrap();
        c.close_search();
        let edited = answer(None, |m| {
            m[0].body = "hello again".into();
            m[0].revision = Some(1);
        });
        c.finish(edited, now);
        assert!(c.change.idle());
        assert_eq!(page(&mut c).messages[0].body, "hello again");
    }

    #[test]
    fn an_edit_or_deletion_in_results_shows_there_and_in_the_history_behind_them() {
        let now = Instant::now();
        for deleted in [false, true] {
            let mut c = open();
            search(&mut c);
            let message = page(&mut c).messages[1].clone();
            if deleted {
                c.change.start(&message, "test", false);
            } else {
                c.change = Change::editing(&message, "hello again");
            }
            let apply = Request::Apply(c.change.target().unwrap().clone());
            begin(&mut c, apply).unwrap();
            // The answer is the end of the history, as it is now.
            let latest = answer(None, |m| {
                m[0].body = "hello again".into();
                m[0].revision = Some(1);
                m.retain(|_| !deleted);
            });
            c.finish(latest, now);
            assert!(c.searching());
            let body = |c: &Conversation| {
                let message = c.state.page().unwrap().message("old")?;
                Some((message.body.clone(), message.revision))
            };
            let expected = (!deleted).then(|| ("hello again".to_owned(), Some(1)));
            assert_eq!(body(&c), expected);
            assert!(c.state.page().unwrap().message("early").is_some());
            // The server has the last word on what still matches.
            assert_eq!(due(&c, now), Some(now));
            c.close_search();
            assert_eq!(body(&c), expected);
        }
    }

    #[test]
    fn older_results_join_the_others_and_leave_the_history_alone() {
        let mut c = open();
        search(&mut c);
        let older = page(&mut c).older().unwrap();
        assert!(older == Request::Search("hello".into(), Some("early".into())));
        begin(&mut c, older).unwrap();
        c.finish(answer(None, |m| m[0].id = "first".into()), Instant::now());
        assert_eq!(ids(&c), ["first", "early", "old"]);
        // Another word replaces them all.
        begin(&mut c, Request::Search("he".into(), None)).unwrap();
        c.finish(reply(None), Instant::now());
        assert_eq!(ids(&c), ["old"]);
        assert!(c.searching());
        c.close_search();
        assert!(!c.searching());
        assert_eq!(ids(&c), ["old"]);
    }

    #[test]
    fn a_new_block_also_takes_the_history_behind_a_search() {
        let mut c = open();
        search(&mut c);
        c.hide_history();
        assert!(matches!(c.state, State::Initial));
        c.close_search();
        assert!(c.state.page().is_none());
    }

    // Requests share one connection.

    #[test]
    fn one_request_runs_at_a_time_and_only_its_own_conversation_reads_the_answer() {
        let now = Instant::now();
        let mut c = open();
        let (tx, rx) = oneshot::channel();
        c.begin(Request::Refresh(None), rx).unwrap();
        let mut chats = chats(c);
        chats.open("group", "other", Access::Writable);
        assert!(matches!(chats.next(true, now), Next::Nothing));
        let late = answer(None, |m| m[0].body = "from text".into());
        tx.send(late).unwrap();
        for chat in chats.all() {
            chat.take_reply(now);
        }
        assert!(matches!(chats.open.as_ref().unwrap().state, State::Initial));
        let left = chats.kept[0].state.page().unwrap();
        assert_eq!(left.messages[0].body, "from text");
        // Now the open conversation has its turn.
        assert!(matches!(
            chats.next(true, now),
            Next::Send {
                index: 0,
                request: Request::Read(None),
                asked: false
            }
        ));
    }

    #[test]
    fn what_the_user_asked_for_goes_before_timed_reads_and_messages_leave_from_anywhere() {
        let now = Instant::now();
        let mut c = open();
        c.draft = "from text".into();
        c.post();
        let mut chats = chats(c);
        chats.open("group", "other", Access::Writable);
        assert!(matches!(
            chats.next(false, now),
            Next::Send {
                index: 1,
                request: Request::Send(_),
                asked: true
            }
        ));
        // Asking for a page here comes first.
        chats.open.as_mut().unwrap().asked = Some(Request::Read(None));
        assert!(matches!(
            chats.next(false, now),
            Next::Send {
                index: 0,
                request: Request::Read(None),
                asked: true
            }
        ));
        assert!(matches!(
            chats.next(false, now),
            Next::Send { index: 1, .. }
        ));
    }

    #[test]
    fn only_a_conversation_on_screen_reads_by_itself() {
        let mut chats = chats(open());
        let later = Instant::now() + REFRESH;
        assert!(matches!(chats.next(false, later), Next::Nothing));
        assert!(matches!(
            chats.next(true, later),
            Next::Send {
                request: Request::Refresh(None),
                asked: false,
                ..
            }
        ));
        let early = Instant::now();
        assert!(matches!(chats.next(true, early), Next::At(due) if due > early));
        // A lost connection has its own waiting time.
        chats.link.connect(Socket::Demo(vec![]));
        for _ in 0..6 {
            chats.link.closed(Trouble::Unreachable, early);
            chats.link.connect(Socket::Demo(vec![]));
        }
        chats.link.closed(Trouble::Unreachable, early);
        let wake = chats.link.wake().unwrap();
        assert!(wake > later);
        assert!(matches!(chats.next(true, later), Next::At(due) if due == wake));
        chats.link.hurry(later);
        assert!(matches!(chats.next(true, later), Next::Send { .. }));
    }

    #[test]
    fn a_lost_connection_keeps_every_page_and_reads_again_once_it_is_back() {
        let now = Instant::now();
        let mut c = open();
        c.draft = "unsent".into();
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.lost(now);
        assert!(c.state.page().is_some());
        assert_eq!(due(&c, now), Some(now));
        assert_eq!(c.draft, "unsent");
        // The same while nothing ran.
        c.lost(now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
    }

    #[test]
    fn offline_nothing_waits_and_without_an_address_a_message_says_so() {
        let now = Instant::now();
        let mut c = open();
        c.draft = "hello".into();
        c.post();
        let mut chats = chats(c);
        let next = |chats: &mut Chats| match chats.next(true, now) {
            Next::Send { index, request, .. } => (index, request),
            _ => panic!("a message waits"),
        };
        let (index, request) = next(&mut chats);
        chats.send(index, request, Reach::Down, now);
        let (index, request) = next(&mut chats);
        chats.send(index, request, Reach::Nowhere, now);
        let c = chats.open.as_ref().unwrap();
        assert_eq!(
            unsent(c),
            [("hello", Delivery::Failed(GroupError::Unavailable))]
        );
    }

    // Messages on their way.

    #[test]
    fn messages_go_out_in_order_and_typing_never_waits_for_them() {
        let now = Instant::now();
        let mut c = open();
        c.draft = "one".into();
        let (first, command) = post(&mut c);
        assert!(matches!(command, GroupCommand::PostMessage { body, .. } if body == "one"));
        c.draft = "two".into();
        c.post();
        c.draft = "typing three".into();
        assert_eq!(
            unsent(&c),
            [("one", Delivery::Waiting), ("two", Delivery::Waiting)]
        );
        c.finish(reply(Some(&first)), now);
        assert_eq!(unsent(&c), [("two", Delivery::Waiting)]);
        assert_eq!(c.draft, "typing three");
        let next = c.chosen().unwrap();
        assert!(matches!(begin(&mut c, next),
            Some(GroupCommand::PostMessage { body, .. }) if body == "two"));
    }

    #[test]
    fn a_failed_message_holds_up_the_rest_until_the_user_decides() {
        let now = Instant::now();
        for error in [
            GroupError::Unavailable,
            GroupError::RateLimited,
            GroupError::LimitReached,
            GroupError::Invalid,
        ] {
            let mut c = open();
            c.draft = "one".into();
            let (nonce, first) = post(&mut c);
            c.draft = "two".into();
            c.post();
            c.finish(Err(error), now);
            // Nothing is sent again by itself, and the page is still there.
            assert_eq!(
                unsent(&c),
                [("one", Delivery::Failed(error)), ("two", Delivery::Waiting)]
            );
            assert!(c.chosen().is_none());
            assert!(matches!(c.state, State::Ready { .. }));
            c.resend();
            let again = c.chosen().unwrap();
            assert!(again == Request::Send(nonce.clone()));
            assert_eq!(begin(&mut c, again), Some(first));
            c.finish(reply(Some(&nonce)), now);
            assert_eq!(unsent(&c), [("two", Delivery::Waiting)]);
        }
    }

    #[test]
    fn a_failed_message_goes_back_to_the_composer_above_newer_text_or_away() {
        let now = Instant::now();
        let mut c = open();
        let message = page(&mut c).messages[0].clone();
        c.reply.select(&message);
        c.draft = "one".into();
        post(&mut c);
        // It is on its way, so there is nothing to take back yet.
        assert!(c.discard().is_none());
        c.recall();
        assert!(c.draft.is_empty());
        c.finish(Err(GroupError::Unavailable), now);
        c.draft = "two".into();
        c.recall();
        assert_eq!(c.draft, "one\ntwo");
        assert_eq!(c.reply.target().unwrap().id, "old");
        assert!(c.outbox.is_empty());
        post(&mut c);
        c.finish(Err(GroupError::Unavailable), now);
        assert_eq!(c.discard().unwrap().body, "one\ntwo");
        assert!(c.outbox.is_empty() && c.draft.is_empty());
    }

    /// BUGS.md, D8.
    #[test]
    fn text_that_cannot_go_out_is_never_lost() {
        let mut c = open();
        for long in [
            "a".repeat(MAX_MESSAGE_BYTES + 1),
            "é".repeat(MAX_MESSAGE_BYTES),
        ] {
            c.draft = long.clone();
            c.post();
            assert!(c.outbox.is_empty() && c.draft == long);
        }
        // The server can refuse what this side found all right.
        let words = "a".repeat(MAX_MESSAGE_BYTES);
        c.draft = words.clone();
        post(&mut c);
        c.finish(Err(GroupError::Invalid), Instant::now());
        assert_eq!(c.outbox[0].body, words);
        c.recall();
        assert_eq!(c.draft, words);
        // The reply it belongs to counts as well.
        let message = page(&mut c).messages[0].clone();
        c.reply.select(&message);
        page(&mut c).messages.clear();
        c.post();
        assert!(c.outbox.is_empty() && c.draft == words);
        assert!(c.reply.target().is_some());
    }

    #[test]
    fn a_draft_goes_out_without_what_nobody_can_see() {
        assert_eq!(tidy("\n\n  hi \u{7}you\r\n\t \n"), "  hi you");
        assert_eq!(tidy(" \n\t"), "");
        let mut c = open();
        c.draft = "\u{1b}hello \n".into();
        post(&mut c);
        assert_eq!(c.outbox[0].body, "hello");
    }

    #[test]
    fn a_gif_goes_out_alone_with_the_chosen_reply_and_leaves_the_box_as_it_is() {
        const GIF: &str = "https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat";
        let link = GifLink::parse(GIF).expect("a link");
        let mut c = open();
        c.draft = "half a sentence ".into();
        c.files = files::Files::with_file("map.png");
        let message = page(&mut c).messages[0].clone();
        c.reply.select(&message);
        c.post_gif(&link);
        let sent = &c.outbox[0];
        assert_eq!(sent.body, GIF);
        let answered = sent.reply.as_ref().expect("a reply");
        assert_eq!(answered.target.id, message.id);
        assert_eq!(c.outbox.len(), 1);
        assert!(c.draft == "half a sentence " && c.files.chosen().is_some());
        assert!(c.reply.answered().is_none() && c.cursor == Cursor::Composer);
        // The message that it would answer is gone. Nothing goes out without it.
        c.reply.select(&message);
        page(&mut c).messages.clear();
        c.post_gif(&link);
        assert!(c.outbox.len() == 1 && c.reply.answered().is_some());
    }

    #[test]
    fn a_file_takes_the_text_with_it_unless_the_text_answers_somebody() {
        let with_file = |draft: &str| {
            let mut c = open();
            c.draft = draft.into();
            c.files = files::Files::with_file("map.png");
            c
        };
        for draft in ["look", ""] {
            let mut c = with_file(draft);
            assert!(c.sendable(&tidy(&c.draft)));
            c.post();
            assert!(c.outbox.is_empty() && c.draft.is_empty());
            assert_eq!(c.files.caption(), Some(draft));
            // It is on its way, and typing goes on.
            c.draft = "next".into();
            c.post();
            assert_eq!(unsent(&c), [("next", Delivery::Waiting)]);
            assert_eq!(c.files.caption(), Some(draft));
        }
        // The server takes no file as an answer.
        let mut c = with_file("yes");
        let message = page(&mut c).messages[0].clone();
        c.reply.select(&message);
        c.post();
        assert_eq!(unsent(&c), [("yes", Delivery::Waiting)]);
        assert!(c.outbox[0].reply.is_some());
        assert_eq!(c.files.caption(), Some(""));
    }

    #[test]
    fn a_message_can_go_out_while_another_one_is_being_edited() {
        let mut c = open();
        let message = page(&mut c).messages[0].clone();
        c.change = Change::editing(&message, "half done");
        c.draft = "meanwhile".into();
        let (nonce, _) = post(&mut c);
        c.finish(reply(Some(&nonce)), Instant::now());
        assert!(matches!(&c.change, Change::Editing { body, .. } if body == "half done"));
    }

    #[test]
    fn a_message_written_before_the_first_page_arrives_still_goes_out() {
        let mut c = Conversation::new("group", "text", Access::Writable);
        c.draft = "early".into();
        let (nonce, _) = post(&mut c);
        c.finish(Err(GroupError::RateLimited), Instant::now());
        assert!(matches!(c.state, State::Initial));
        c.resend();
        let again = c.chosen().unwrap();
        begin(&mut c, again).unwrap();
        c.finish(reply(Some(&nonce)), Instant::now());
        assert!(c.outbox.is_empty() && c.state.page().is_some());
    }

    #[test]
    fn replies_freeze_on_retry_clear_on_ack_and_never_fall_back_to_plain() {
        let mut c = open();
        c.draft = "answer".into();
        let old = page(&mut c).messages[0].clone();
        assert!(c.reply.valid_on(c.state.page().unwrap()));
        c.reply.select(&old);
        page(&mut c).messages[0].revision = Some(1);
        assert!(!c.reply.valid_on(c.state.page().unwrap()));
        // The answered message changed, so nothing goes out as a plain post.
        c.post();
        assert!(c.outbox.is_empty() && c.draft == "answer");
        c.reply.clear();
        let current = page(&mut c).messages[0].clone();
        c.reply.select(&current);
        let (nonce, first) = post(&mut c);
        assert!(c.reply.target().is_none());
        assert!(
            matches!(&first,GroupCommand::PostMessage{reply_to:Some(t),..} if t.id=="old" && t.revision==1)
        );
        c.finish(Err(GroupError::Unavailable), Instant::now());
        c.resend();
        let again = c.chosen().unwrap();
        assert_eq!(begin(&mut c, again), Some(first));
        c.finish(reply(Some(&nonce)), Instant::now());
        assert!(c.outbox.is_empty());
    }

    #[test]
    fn answering_a_message_from_before_the_page_is_up_to_the_server() {
        let mut c = open();
        let old = page(&mut c).messages[0].clone();
        c.reply.select(&old);
        let newer = |sent_at| {
            answer(None, |m| {
                m[0].id = "newer".into();
                m[0].sent_at = sent_at;
            })
        };
        // The page starts after it now.
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(newer(old.sent_at + 1), Instant::now());
        assert!(c.reply.valid_on(c.state.page().unwrap()));
        // The page would have it if it still existed.
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(newer(old.sent_at), Instant::now());
        assert!(!c.reply.valid_on(c.state.page().unwrap()));
    }

    #[test]
    fn retry_never_changes_nonce_or_body_and_denial_clears_everything() {
        let mut c = open();
        c.draft = "secret".into();
        let (nonce, first) = post(&mut c);
        c.lost(Instant::now());
        assert_eq!(
            unsent(&c),
            [("secret", Delivery::Failed(GroupError::Unavailable))]
        );
        // A late answer belongs to a request that is over.
        c.finish(reply(Some(&nonce)), Instant::now());
        assert_eq!(c.outbox.len(), 1);
        assert!(begin(&mut c, Request::Send("other".into())).is_none());
        // Not before the user says so.
        assert!(begin(&mut c, Request::Send(nonce.clone())).is_none());
        c.resend();
        assert_eq!(begin(&mut c, Request::Send(nonce)), Some(first));
        c.draft = "more".into();
        c.finish(Err(GroupError::Forbidden), Instant::now());
        assert!(matches!(c.state, State::Denied(GroupError::Forbidden)));
        assert!(c.draft.is_empty() && c.outbox.is_empty());
        assert!(begin(&mut c, Request::Read(None)).is_none());
        // The user can still ask again.
        c.reopen();
        assert!(begin(&mut c, Request::Read(None)).is_some());
    }

    #[test]
    fn wrong_ack_or_channel_never_displays_private_body() {
        for wrong in [true, false] {
            let mut c = open();
            c.draft = "private".into();
            let (nonce, _) = post(&mut c);
            if wrong {
                c.channel = "other".into();
            }
            let ack = if wrong { &nonce } else { "wrong" };
            c.finish(reply(Some(ack)), Instant::now());
            assert!(matches!(c.state, State::Denied(GroupError::Invalid)));
            assert!(c.outbox.is_empty() && c.draft.is_empty());
        }
    }

    #[test]
    fn an_answer_that_arrived_before_the_socket_closed_still_counts() {
        let now = Instant::now();
        let mut c = open();
        c.draft = "hello".into();
        c.post();
        let (tx, rx) = oneshot::channel();
        let request = c.chosen().unwrap();
        let Request::Send(nonce) = request.clone() else {
            panic!()
        };
        c.begin(request, rx).unwrap();
        tx.send(reply(Some(&nonce))).unwrap();
        assert!(c.take_reply(now));
        c.lost(now);
        assert!(c.outbox.is_empty());
        assert_eq!(due(&c, now), Some(now));
    }

    // Pages.

    #[test]
    fn a_reaction_leaves_the_page_and_the_draft_alone_and_its_message_says_that_it_failed() {
        for error in [
            GroupError::Unavailable,
            GroupError::RateLimited,
            GroupError::Conflict,
            GroupError::NotFound,
            GroupError::LimitReached,
            GroupError::Invalid,
        ] {
            let now = Instant::now();
            let mut c = open();
            c.draft = "in progress".into();
            page(&mut c).before = Some("cursor".into());
            page(&mut c).filter = Filter::Matching("hello".into());
            c.reactions.press(wish("old", "👍", true), true, None);
            let react = c.chosen().unwrap();
            assert!(
                matches!(begin(&mut c, react),Some(GroupCommand::SetReaction{active:true,before:Some(id),query:Some(term),..}) if id=="cursor" && term=="hello")
            );
            c.finish(answer(None, |_| {}), now);
            assert!(c.reactions.next().is_none());
            assert!(page(&mut c).mark(true).is_none());
            c.reactions.press(wish("old", "👍", false), true, None);
            let react = c.chosen().unwrap();
            assert!(
                matches!(begin(&mut c, react),Some(GroupCommand::SetReaction{active:false,before:Some(id),query:Some(term),..}) if id=="cursor" && term=="hello")
            );
            c.finish(Err(error), now);
            assert_eq!(c.draft, "in progress");
            assert_eq!(c.reactions.failed("old"), Some(error));
            assert!(matches!(c.state, State::Ready { .. }));
            // It waits for the user, and the page is read again: at once, or when the server has time.
            assert!(c.chosen().is_none());
            let rest = match error {
                GroupError::Unavailable | GroupError::RateLimited => REFRESH,
                _ => Duration::ZERO,
            };
            assert_eq!(due(&c, now), Some(now + rest));
            c.reactions.retry("old");
            assert!(matches!(c.chosen(), Some(Request::React(wish, _)) if !wish.active));
        }
    }

    /// Older servers end the connection over a command that they do not know.
    #[test]
    fn each_server_gets_only_the_reactions_that_its_page_shows_it_to_know() {
        let press = |c: &mut Conversation, emoji: &str, few: bool| {
            c.reactions.press(wish("old", emoji, true), few, None);
            c.chosen()
        };
        let mut c = open();
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        let react = press(&mut c, "🎂", false).unwrap();
        assert!(matches!(begin(&mut c, react),
            Some(GroupCommand::React { emoji, active: true, .. }) if emoji == "🎂"));
        // The next server can be an older one, so the page comes first.
        let now = Instant::now();
        c.lost(now);
        c.reactions.retry("old");
        assert!(c.chosen().is_none());
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(reply(None), now);
        assert!(c.chosen().is_none());
        assert_eq!(c.reactions.failed("old"), Some(GroupError::Invalid));
        let react = press(&mut c, "👍", true).unwrap();
        assert!(matches!(
            begin(&mut c, react),
            Some(GroupCommand::SetReaction {
                reaction: clarity_protocol::Reaction::Like,
                ..
            })
        ));
        // One that is not on the page tells nothing about the server.
        let mut c = open();
        c.reactions.press(wish("found", "👍", true), false, None);
        assert!(c.chosen().is_none() && c.reactions.next().is_none());
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        c.reactions.press(wish("found", "👍", true), false, None);
        assert!(matches!(c.chosen(), Some(Request::React(..))));
    }

    #[test]
    fn a_reaction_pressed_while_the_server_is_away_goes_out_once_it_is_back() {
        let now = Instant::now();
        let mut c = open();
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        c.lost(now);
        c.reactions.press(wish("old", "👍", true), false, None);
        // Several tries fail.
        for _ in 0..3 {
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.lost(now);
            c.lost(now);
        }
        assert_eq!(c.reactions.failed("old"), None);
        assert!(c.chosen().is_none());
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(answer(None, |m| m[0].emoji_reactions = Some(vec![])), now);
        assert!(matches!(c.chosen(), Some(Request::React(..))));
    }

    #[test]
    fn a_waiting_reaction_goes_out_from_a_conversation_that_nobody_looks_at() {
        let now = Instant::now();
        let mut c = open();
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        let mut chats = chats(c);
        chats.link.connect(Socket::Demo(vec![]));
        chats.closed(Trouble::Unreachable, now);
        let c = chats.open.as_mut().unwrap();
        c.reactions.press(wish("old", "👍", true), false, None);
        chats.open("group", "other", Access::Writable);
        chats.open = None;
        // It does not hurry the next try.
        let wake = chats.link.wake().unwrap();
        assert!(matches!(chats.next(true, now), Next::At(due) if due == wake));
        let Next::Send { index, request, .. } = chats.next(false, wake) else {
            panic!("its page has to be read first")
        };
        assert!(index == 0 && request == Request::Refresh(None));
        let c = &mut chats.kept[0];
        begin(c, request).unwrap();
        c.finish(answer(None, |m| m[0].emoji_reactions = Some(vec![])), wake);
        let next = chats.next(false, wake);
        assert!(matches!(
            next,
            Next::Send {
                request: Request::React(..),
                ..
            }
        ));
    }

    /// Who runs the server put its backup back.
    #[test]
    fn a_server_that_went_back_to_an_older_version_gets_no_command_that_it_does_not_know() {
        let now = Instant::now();
        for searched in [false, true] {
            let mut c = open();
            let mut messages = page(&mut c).messages.clone();
            messages.insert(
                0,
                ChannelMessage {
                    id: "earlier".into(),
                    ..messages[0].clone()
                },
            );
            for message in &mut messages {
                message.emoji_reactions = Some(vec![]);
            }
            page(&mut c).messages = messages;
            if searched {
                search(&mut c);
                c.finish(hits(), now);
            }
            c.lost(now);
            if searched {
                c.close_search();
            }
            c.reactions.press(wish("earlier", "👍", true), false, None);
            assert!(c.chosen().is_none(), "it reads the page first");
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.finish(reply(None), now);
            assert_eq!(ids(&c), ["earlier", "old"]);
            let react = c.chosen().unwrap();
            assert!(matches!(
                begin(&mut c, react),
                Some(GroupCommand::SetReaction { .. })
            ));
        }
    }

    #[test]
    fn a_refused_emoji_leaves_the_others_on_their_way() {
        let now = Instant::now();
        let mut c = open();
        page(&mut c).messages[0].emoji_reactions = Some(vec![by("❤️", &["dan"])]);
        c.reactions.press(wish("old", "🎂", true), false, None);
        let react = c.chosen().unwrap();
        begin(&mut c, react).unwrap();
        c.reactions.press(wish("old", "❤️", true), false, None);
        c.finish(Err(GroupError::LimitReached), now);
        let react = c.chosen().unwrap();
        assert!(matches!(&react, Request::React(wish, _) if wish.emoji == "❤️"));
        begin(&mut c, react).unwrap();
        c.finish(
            answer(None, |m| {
                m[0].emoji_reactions = Some(vec![by("❤️", &["dan", "test"])]);
            }),
            now,
        );
        assert!(c.chosen().is_none());
        assert_eq!(c.reactions.failed("old"), Some(GroupError::LimitReached));
    }

    #[test]
    fn quick_presses_end_where_the_last_one_says() {
        let mut c = open();
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        let press = |c: &mut Conversation, active| {
            let running = match &c.state {
                State::Pending {
                    request: Request::React(running, _),
                    ..
                } => Some(running),
                _ => None,
            };
            c.reactions.press(wish("old", "👍", active), false, running);
        };
        press(&mut c, true);
        let react = c.chosen().unwrap();
        begin(&mut c, react).unwrap();
        press(&mut c, false);
        press(&mut c, true);
        press(&mut c, false);
        let mine = |c: &Conversation| {
            let page = c.state.page().unwrap();
            let shown = c.reactions.shown(&page.messages[0], "test");
            shown.iter().any(|one| one.mine)
        };
        assert!(!mine(&c));
        let liked = answer(None, |m| {
            m[0].emoji_reactions = Some(vec![by("👍", &["test"])])
        });
        c.finish(liked, Instant::now());
        assert!(!mine(&c));
        let react = c.chosen().unwrap();
        assert!(matches!(
            begin(&mut c, react),
            Some(GroupCommand::React { active: false, .. })
        ));
        c.finish(
            answer(None, |m| m[0].emoji_reactions = Some(vec![])),
            Instant::now(),
        );
        assert!(!mine(&c) && c.chosen().is_none());
    }

    #[test]
    fn changed_or_deleted_messages_keep_the_draft_and_reload_latest_history() {
        let older = || Some("old".to_owned());
        for (request, before) in [
            (None, None),
            (Some(Request::Read(older())), None),
            (Some(Request::Search("hello".into(), older())), None),
            (Some(Request::Refresh(None)), older()),
        ] {
            for error in [GroupError::NotFound, GroupError::Conflict] {
                let now = Instant::now();
                let mut c = open();
                let message = page(&mut c).messages[0].clone();
                c.reply.select(&message);
                page(&mut c).before = before.clone();
                match &request {
                    None => {
                        c.draft = "in progress".into();
                        post(&mut c);
                    }
                    Some(request) => {
                        c.draft = "in progress".into();
                        begin(&mut c, request.clone()).unwrap();
                    }
                }
                c.finish(Err(error), now);
                assert!(matches!(
                    &c.state,
                    State::Retry { request: Request::Read(None), error: e, page: Some(_), again }
                        if *e == error && *again == Again::At(now)
                ));
                begin(&mut c, Request::Read(None)).unwrap();
                c.finish(answer(None, |m| m.clear()), Instant::now());
                // A message that was refused is still there to take back.
                assert_eq!(c.failed().is_some(), request.is_none());
                c.recall();
                assert_eq!(c.draft, "in progress");
                // The pinned original is gone, so nothing sends as a plain post.
                c.post();
                assert!(c.outbox.is_empty());
                c.reply.clear();
                c.post();
                assert_eq!(unsent(&c), [("in progress", Delivery::Waiting)]);
            }
        }
    }

    #[test]
    fn a_missing_channel_still_retires_the_draft() {
        for request in [
            Request::Refresh(None),
            Request::Read(None),
            Request::Search("hello".into(), None),
        ] {
            let mut c = open();
            c.draft = "in progress".into();
            begin(&mut c, request).unwrap();
            c.finish(Err(GroupError::NotFound), Instant::now());
            assert!(matches!(c.state, State::Denied(GroupError::NotFound)));
            assert!(c.draft.is_empty());
        }
    }

    #[test]
    fn searches_preserve_filter_on_refresh_and_older_pages_without_marking_read() {
        let mut c = open();
        let search = Request::Search("hello".into(), None);
        assert!(matches!(
            begin(&mut c, search.clone()),
            Some(GroupCommand::SearchMessages { before: None, .. })
        ));
        c.finish(answer(None, |m| m[0].unread = Some(true)), Instant::now());
        assert!(page(&mut c).fetch(None) == search);
        assert!(page(&mut c).mark(true).is_none());
        assert!(c.auto_mark(true, true).is_none());
        let older = page(&mut c).fetch(Some("old".into()));
        assert!(
            matches!(begin(&mut c, older),Some(GroupCommand::SearchMessages{query,before:Some(id),..}) if query=="hello" && id=="old")
        );
    }

    #[test]
    fn a_failed_older_page_keeps_the_history_and_asks_for_the_same_page() {
        let now = Instant::now();
        for request in [
            Request::Read(Some("old".into())),
            Request::Search("hello".into(), None),
        ] {
            let mut c = open();
            begin(&mut c, request.clone()).unwrap();
            c.finish(Err(GroupError::RateLimited), now);
            assert_eq!(c.state.page().unwrap().messages.len(), 1);
            let (at, next) = c.automatic(true, now).unwrap();
            assert!(at == now + REFRESH && next == request);
            assert!(c.automatic(false, now).is_none());
            // Writes wait for a page the server confirmed.
            c.reactions.press(wish("old", "👍", true), true, None);
            assert!(c.chosen().is_none());
            assert!(begin(&mut c, Request::Mark("old".into())).is_none());
            // The user need not wait.
            begin(&mut c, request).unwrap();
        }
    }

    #[test]
    fn a_busy_timed_refresh_keeps_the_page_and_an_open_edit() {
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            let mut c = open();
            let now = Instant::now();
            let message = page(&mut c).messages[0].clone();
            c.change = Change::editing(&message, "half done");
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.finish(Err(error), now);
            assert!(!c.change.idle());
            assert!(matches!(&c.state, State::Ready { page, due }
                if page.messages[0].id == message.id && *due == now + REFRESH));
            // Losing the socket is no reason to lose them either.
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.lost(now);
            assert!(matches!(&c.state, State::Ready { page, due }
                if page.messages[0].id == message.id && *due == now));
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.finish(reply(None), now);
            assert!(matches!(&c.change, Change::Editing { body, .. } if body == "half done"));
        }
    }

    #[test]
    fn a_refresh_lost_with_its_socket_retries_the_displayed_search_cursor() {
        let mut c = open();
        let now = Instant::now();
        let query = Request::Search("hello".into(), Some("old".into()));
        begin(&mut c, query).unwrap();
        c.finish(reply(None), now);
        let displayed = |c: &mut Conversation| {
            matches!(begin(c, Request::Refresh(None)),
                Some(GroupCommand::SearchMessages { query, before: Some(id), .. })
                    if query == "hello" && id == "old")
        };
        assert!(displayed(&mut c));
        c.lost(now);
        assert!(matches!(
            c.automatic(true, now),
            Some((due, Request::Refresh(None))) if due == now
        ));
        assert!(displayed(&mut c));
        c.finish(reply(None), now);
        assert!(matches!(&c.state, State::Ready {page,..}
            if matches!(&page.filter, Filter::Matching(term) if term == "hello")
            && page.before.as_deref() == Some("old") && page.mark(true).is_none()));
    }

    #[test]
    fn duplicate_history_stops_paging() {
        let mut c = open();
        begin(&mut c, Request::Read(Some("old".into()))).unwrap();
        c.finish(reply(None), Instant::now());
        assert_eq!(page(&mut c).messages.len(), 1);
        assert!(page(&mut c).older().is_none());
    }

    #[test]
    fn paging_preserves_draft_and_post_returns_to_latest() {
        let mut c = open();
        c.draft = "draft".into();
        let now = Instant::now();
        assert!(
            matches!(begin(&mut c, Request::Read(Some("old".into()))),Some(GroupCommand::History{before:Some(id),..}) if id=="old")
        );
        assert!(begin(&mut c, Request::Refresh(None)).is_none());
        c.finish(answer(None, |m| m[0].id = "earlier".into()), now);
        assert!(page(&mut c).older() == Some(Request::Read(Some("earlier".into()))));
        let react = Request::React(wish("earlier", "👍", true), Some("old".into()));
        assert!(matches!(
            begin(&mut c, react),
            Some(GroupCommand::SetReaction { before: Some(id), .. }) if id == "old"
        ));
        let reacted = answer(None, |m| {
            m[0].id = "earlier".into();
            m[0].body = "updated".into();
        });
        c.finish(reacted, now);
        assert_eq!(page(&mut c).messages[0].body, "updated");
        assert_eq!(page(&mut c).messages[1].id, "old");
        assert!(matches!(
            begin(&mut c, Request::Refresh(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        let tail = answer(None, |m| {
            let mut new = m[0].clone();
            new.id = "new".into();
            m.push(new);
        });
        c.finish(tail, now);
        let ids: Vec<_> = page(&mut c).messages.iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, ["earlier", "old", "new"]);
        assert_eq!(c.draft, "draft");
        let (nonce, _) = post(&mut c);
        c.finish(reply(Some(&nonce)), now);
        assert!(matches!(
            c.state,
            State::Ready {
                page: Page { before: None, .. },
                ..
            }
        ));
    }

    #[test]
    fn a_page_that_replaces_another_starts_where_the_reader_was() {
        let react = Request::React(wish("old", "👍", true), None);
        for request in [
            Request::Read(None),
            Request::Read(Some("old".into())),
            Request::Refresh(None),
            react,
            Request::Mark("old".into()),
        ] {
            let mut c = open();
            page(&mut c).scroll.show("old");
            // Two answers can arrive before the next frame.
            for _ in 0..2 {
                begin(&mut c, request.clone()).unwrap();
                c.finish(reply(None), Instant::now());
                let page = page(&mut c);
                assert!(!page.scroll.at_end(), "the reader was sent to the end");
            }
        }
        // What the user sends is at the end, and so are results.
        let mut c = open();
        page(&mut c).scroll.show("old");
        search(&mut c);
        assert!(page(&mut c).scroll.at_end());
        c.close_search();
        assert!(!page(&mut c).scroll.at_end());
        c.draft = "hello".into();
        c.post();
        assert!(page(&mut c).scroll.at_end());
    }

    // Reading.

    fn unread() -> Conversation {
        let mut c = open();
        let page = page(&mut c);
        let mut msg = page.messages[0].clone();
        msg.id = "new".into();
        msg.unread = Some(true);
        page.messages.push(msg.clone());
        msg.id = "mine".into();
        msg.unread = Some(false);
        page.messages.push(msg);
        assert_eq!(page.first_unread(), Some(1));
        c
    }

    #[test]
    fn unread_before_latest_page_requires_an_explicit_mark() {
        let mut c = open();
        assert!(c.auto_mark(true, true).is_none());
        assert!(page(&mut c).mark(false).is_none());
        let manual = page(&mut c).mark(true).unwrap();
        assert!(
            matches!(begin(&mut c, manual),Some(GroupCommand::MarkRead {through,..}) if through == "old")
        );
    }

    #[test]
    fn only_focused_visible_latest_can_auto_mark_once_and_keeps_the_draft() {
        let mut c = unread();
        c.draft = "in progress".into();
        assert!(c.auto_mark(false, true).is_none());
        assert!(c.auto_mark(true, false).is_none());
        assert!(begin(&mut c, Request::Mark("new".into())).is_none());
        let mark = c.auto_mark(true, true).unwrap();
        assert!(
            matches!(begin(&mut c, mark), Some(GroupCommand::MarkRead{through,..}) if through=="mine")
        );
        assert!(c.auto_mark(true, true).is_none());
        c.finish(reply(None), Instant::now());
        assert!(c.auto_mark(true, true).is_none());
        assert_eq!(c.draft, "in progress");
    }

    #[test]
    fn stale_mark_response_cannot_trigger_a_write_loop() {
        let mut c = unread();
        let stale = GroupReply::Messages {
            group_id: c.group.clone(),
            channel_id: c.channel.clone(),
            messages: page(&mut c).messages.clone(),
            has_older: false,
            activity: None,
            ack: None,
        };
        let mark = c.auto_mark(true, true).unwrap();
        begin(&mut c, mark).unwrap();
        c.finish(Ok(stale), Instant::now());
        assert!(c.auto_mark(true, true).is_none());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                again: Again::WhenAsked,
                ..
            }
        ));
        assert!(c.automatic(true, Instant::now() + REFRESH).is_none());
    }

    #[test]
    fn a_refused_read_marker_keeps_the_page_without_looping() {
        for error in [
            GroupError::RateLimited,
            GroupError::Unavailable,
            GroupError::NotFound,
            GroupError::Conflict,
        ] {
            let mut c = unread();
            let now = Instant::now();
            let mark = c.auto_mark(true, true).unwrap();
            begin(&mut c, mark).unwrap();
            c.finish(Err(error), now);
            assert!(matches!(&c.state, State::Ready { page, due }
                if !page.messages.is_empty() && *due == now + REFRESH));
            assert!(c.auto_mark(true, true).is_none());
            assert!(page(&mut c).mark(false).is_some());
            let messages = page(&mut c).messages.clone();
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.finish(answer(None, |m| *m = messages), now);
            assert!(c.auto_mark(true, true).is_some());
        }
    }

    #[test]
    fn older_pages_never_advance_and_a_lost_marker_only_reads() {
        let mut c = unread();
        page(&mut c).before = Some("cursor".into());
        assert!(c.auto_mark(true, true).is_none());
        assert!(begin(&mut c, Request::Mark("mine".into())).is_none());
        let mut c = unread();
        let now = Instant::now();
        begin(&mut c, Request::Mark("mine".into())).unwrap();
        c.lost(now);
        assert!(matches!(
            c.automatic(true, now),
            Some((due, Request::Refresh(None))) if due == now
        ));
        assert!(c.auto_mark(true, true).is_none());
    }

    // What the server tells on the connection of the conversations.

    /// The reply with the number of its conversation.
    fn numbered(number: u32, change: impl FnOnce(&mut Vec<ChannelMessage>)) -> Reply {
        let mut reply = answer(None, change);
        if let Ok(GroupReply::Messages { activity, .. }) = &mut reply {
            *activity = Some(number);
        }
        reply
    }

    fn active(number: Option<u32>) -> Vec<GroupSnapshot> {
        let mut groups = counts(0);
        groups[0].channels[0].activity = number;
        groups
    }

    /// Ready with a page that has this number.
    fn listening(number: u32, now: Instant) -> Conversation {
        let mut c = open();
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(numbered(number, |_| {}), now);
        c
    }

    fn commands(chats: &mut Chats) -> &mut Vec<(GroupCommand, oneshot::Sender<Reply>)> {
        match chats.link.socket() {
            Some(Socket::Demo(log)) => log,
            _ => panic!("no connection"),
        }
    }

    #[test]
    fn a_connection_hears_only_from_a_server_that_counts() {
        let now = Instant::now();
        let mut ear = Ear::Deaf;
        ear.told(false);
        assert!(!ear.wants(now) && matches!(ear, Ear::Deaf));
        ear.closed();
        assert!(matches!(ear, Ear::Deaf));
        ear.told(true);
        assert!(ear.wants(now) && matches!(ear, Ear::Off));
        // Every roster says it again.
        for reply in [
            Err(GroupError::Unavailable),
            answer(None, |_| {}),
            Ok(GroupReply::Snapshot {
                groups: active(Some(7)),
            }),
        ] {
            let (tx, rx) = oneshot::channel();
            ear = Ear::Asked(rx);
            ear.told(true);
            assert!(!ear.wants(now) && ear.answered(now).is_none());
            assert!(matches!(ear, Ear::Asked(_)));
            let heard = matches!(reply, Ok(GroupReply::Snapshot { .. }));
            tx.send(reply).unwrap();
            assert_eq!(ear.answered(now).is_some(), heard);
            assert_eq!(matches!(ear, Ear::On), heard);
            assert!(!ear.wants(now));
            assert_eq!(ear.wants(now + readings::SELDOM), !heard);
            assert!(ear.answered(now).is_none());
        }
        ear.closed();
        assert!(matches!(ear, Ear::Off));
        // The worker can end with the question.
        let (tx, rx) = oneshot::channel();
        drop(tx);
        ear = Ear::Asked(rx);
        assert!(ear.answered(now).is_none() && matches!(ear, Ear::Later(_)));
        // The server was replaced by an older one.
        ear.told(false);
        assert!(matches!(ear, Ear::Deaf));
    }

    #[test]
    fn the_list_goes_out_once_after_the_first_page_and_before_the_next_one() {
        let now = Instant::now();
        let mut chats = chats(open());
        chats.link.connect(Socket::Demo(vec![]));
        chats.roster_changed(&active(None), &active(None), now);
        assert!(matches!(chats.next(true, now), Next::At(_)));
        chats.roster_changed(&active(None), &active(Some(3)), now);
        assert!(matches!(chats.next(false, now), Next::Nothing));
        // What the user does comes first.
        let c = chats.open.as_mut().unwrap();
        c.reactions.press(wish("old", "👍", true), true, None);
        assert!(matches!(
            chats.next(true, now),
            Next::Send { asked: true, .. }
        ));
        chats.open.as_mut().unwrap().reactions.forget("old");
        assert!(matches!(chats.next(true, now), Next::Listen));
        chats.ask_to_hear(now);
        assert!(matches!(chats.next(true, now), Next::Nothing));
        let (command, reply) = commands(&mut chats).pop().unwrap();
        assert_eq!(command, GroupCommand::List);
        let groups = active(Some(40));
        reply.send(Ok(GroupReply::Snapshot { groups })).unwrap();
        chats.listen(now);
        // The page came before the numbers, so it is read once more.
        let Next::Send {
            index: 0, request, ..
        } = chats.next(true, now)
        else {
            panic!("the page was not read")
        };
        assert!(request == Request::Refresh(None));
        let c = chats.open.as_mut().unwrap();
        begin(c, request).unwrap();
        c.finish(numbered(40, |_| {}), now);
        assert!(matches!(chats.next(true, now), Next::At(at) if at == now + readings::SELDOM));
        // A new connection has numbers of its own.
        chats.closed(Trouble::Unreachable, now);
        chats.link.connect(Socket::Demo(vec![]));
        assert!(matches!(chats.next(true, now), Next::Listen));
    }

    #[test]
    fn a_page_is_read_again_only_when_its_number_changes() {
        let now = Instant::now();
        let mut c = listening(7, now);
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
        c.heard(7);
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
        c.heard(8);
        assert!(c.automatic(false, now).is_none());
        assert!(matches!(c.automatic(true, now), Some((at, Request::Refresh(None))) if at == now));
        // It changes once more while the answer is on its way, and whichever comes first is right.
        for (heard, again) in [(8, false), (9, true)] {
            begin(&mut c, Request::Refresh(None)).unwrap();
            c.heard(heard);
            c.finish(numbered(8, |_| {}), now);
            assert_eq!(due(&c, now) == Some(now), again, "{heard}");
        }
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(numbered(9, |_| {}), now);
        // A server with no time gets some.
        c.heard(10);
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(Err(GroupError::RateLimited), now);
        assert_eq!(due(&c, now), Some(now + REFRESH));
    }

    #[test]
    fn a_minute_later_everything_in_view_is_read_again() {
        let now = Instant::now();
        let mut c = listening(7, now);
        let State::Ready { due, .. } = &mut c.state else {
            panic!("nothing runs")
        };
        *due = now;
        let (_, request) = c.automatic(true, now).unwrap();
        begin(&mut c, request).unwrap();
        // Refused, it still is old.
        c.finish(Err(GroupError::RateLimited), now);
        assert_eq!(self::due(&c, now), Some(now + REFRESH));
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(numbered(7, |_| {}), now);
        assert_eq!(self::due(&c, now), Some(now + readings::SELDOM));
    }

    #[test]
    fn an_own_command_brings_its_page_and_number_along() {
        let now = Instant::now();
        let mut c = listening(7, now);
        page(&mut c).messages[0].emoji_reactions = Some(vec![]);
        c.reactions.press(wish("old", "👍", true), false, None);
        let react = c.chosen().unwrap();
        begin(&mut c, react).unwrap();
        // The roster with the change can be faster than the answer, or slower.
        c.heard(8);
        let liked = |m: &mut Vec<ChannelMessage>| {
            m[0].emoji_reactions = Some(vec![by("👍", &["test"])]);
        };
        c.finish(numbered(8, liked), now);
        c.heard(8);
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
        c.draft = "hello".into();
        let (nonce, _) = post(&mut c);
        let mut posted = numbered(9, |_| {});
        if let Ok(GroupReply::Messages { ack, .. }) = &mut posted {
            *ack = Some(nonce);
        }
        c.finish(posted, now);
        c.heard(9);
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
    }

    // Parts of a long page.

    fn many(ids: std::ops::Range<usize>) -> impl FnOnce(&mut Vec<ChannelMessage>) {
        move |messages| {
            let one = messages.remove(0);
            messages.extend(ids.map(|i| ChannelMessage {
                id: i.to_string(),
                ..one.clone()
            }));
        }
    }

    /// A hundred messages, and the reader is at some in the middle.
    fn hundred() -> Conversation {
        let mut c = open();
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(numbered(1, many(0..100)), Instant::now());
        page(&mut c).sight = Some(("40".into(), "49".into()));
        c
    }

    #[test]
    fn a_change_reads_what_is_in_view_and_leaves_the_rest_of_the_page_alone() {
        let now = Instant::now();
        let mut c = hundred();
        c.heard(2);
        let (at, request) = c.automatic(true, now).unwrap();
        assert!(at == now && request == Request::Refresh(Some("50".into())));
        assert!(matches!(begin(&mut c, request),
            Some(GroupCommand::History { before: Some(id), .. }) if id == "50"));
        let edited = numbered(2, |m| {
            many(20..50)(m);
            m[25].body = "better".into();
            // Somebody deleted this one.
            m.remove(10);
        });
        c.finish(edited, now);
        let page = page(&mut c);
        assert_eq!(page.messages.len(), 99);
        assert_eq!(page.message("45").unwrap().body, "better");
        assert!(page.message("30").is_none() && page.message("99").is_some());
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
        // The end is still old, for when the reader gets there.
        self::page(&mut c).sight = Some(("90".into(), "99".into()));
        assert!(matches!(
            c.automatic(true, now),
            Some((_, Request::Refresh(None)))
        ));
    }

    #[test]
    fn a_reaction_far_up_brings_the_messages_around_it() {
        let now = Instant::now();
        let mut c = hundred();
        for message in &mut page(&mut c).messages {
            message.emoji_reactions = Some(vec![]);
        }
        c.reactions.press(wish("45", "👍", true), false, None);
        let react = c.chosen().unwrap();
        assert!(matches!(begin(&mut c, react),
            Some(GroupCommand::React { before: Some(id), .. }) if id == "50"));
        let liked = numbered(2, |m| {
            many(20..50)(m);
            m[25].emoji_reactions = Some(vec![by("👍", &["test"])]);
        });
        c.finish(liked, now);
        let page = page(&mut c);
        assert_eq!(page.messages.len(), 100);
        let reactions = |id| page.message(id).unwrap().emoji_reactions.as_ref().unwrap();
        assert_eq!(reactions("45").len(), 1);
        assert_eq!(due(&c, now), Some(now + readings::SELDOM));
    }

    #[test]
    fn a_part_whose_end_nobody_may_read_any_more_goes_away() {
        for error in [GroupError::NotFound, GroupError::Conflict] {
            let now = Instant::now();
            let mut c = hundred();
            c.heard(2);
            let part = Request::Refresh(Some("50".into()));
            begin(&mut c, part).unwrap();
            c.finish(Err(error), now);
            let page = page(&mut c);
            assert_eq!(page.messages[0].id, "51");
            assert!(page.has_older);
            assert_eq!(due(&c, now), Some(now));
        }
    }

    // What a new roster changes.

    fn roster_changed(c: Conversation, old: u32, new: u32, now: Instant) -> Conversation {
        let mut chats = chats(c);
        chats.roster_changed(&counts(old), &counts(new), now);
        chats.open.expect("the channel is still there")
    }

    #[test]
    fn archiving_retires_an_unconfirmed_send_and_its_draft_even_for_the_same_ids() {
        let mut c = open();
        c.draft = "pending".into();
        c.post();
        let request = c.chosen().unwrap();
        let (tx, rx) = oneshot::channel();
        c.begin(request, rx).unwrap();
        c.draft = "more".into();
        let mut chats = chats(c);
        chats.link.connect(Socket::Demo(vec![]));
        chats.reconcile(&archived(0));
        assert!(chats.open.is_none() && chats.kept.is_empty());
        // The server may still answer the old connection. Nobody reads it.
        assert!(!chats.link.is_up());
        assert!(tx.send(reply(Some("n"))).is_err());
        chats.open("group", "text", Access::Archive);
        chats.reconcile(&archived(0));
        let c = chats.open.as_ref().unwrap();
        assert!(c.draft.is_empty() && matches!(c.state, State::Initial));
        // A new conversation with the same person is not the archive.
        chats.reconcile(&counts(0));
        assert!(chats.open.is_none());
    }

    #[test]
    fn archives_only_allow_history_and_never_reload_or_auto_mark() {
        let mut c = Conversation::new("group", "text", Access::Archive);
        let now = Instant::now();
        assert!(matches!(
            begin(&mut c, Request::Read(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(answer(None, |m| m[0].unread = Some(true)), now);
        assert!(c.auto_mark(true, true).is_none());
        assert!(begin(&mut c, Request::Mark("old".into())).is_none());
        c.draft = "never send".into();
        c.post();
        assert!(c.outbox.is_empty());
        assert!(begin(&mut c, Request::Send("nonce".into())).is_none());
        assert!(c.automatic(true, now + REFRESH).is_none());
        // Nothing in it is lost with the connection, and nobody waits for one.
        c.lost(now);
        assert_eq!(page(&mut c).messages.len(), 1);
        assert!(c.automatic(true, now + REFRESH).is_none() && !c.waits());
        // Until somebody reads on.
        let older = Request::Read(Some("old".into()));
        assert!(
            matches!(begin(&mut c, older.clone()),Some(GroupCommand::History{before:Some(cursor),..}) if cursor=="old")
        );
        assert!(c.waits());
        c.lost(now);
        assert_eq!(page(&mut c).messages.len(), 1);
        assert!(c.automatic(true, now) == Some((now, older.clone())) && c.waits());
        begin(&mut c, older).unwrap();
        c.finish(Err(GroupError::Forbidden), now);
        assert!(matches!(c.state, State::Denied(_)) && !c.waits());
    }

    #[test]
    fn a_new_visible_block_or_loss_of_membership_retires_pending_history() {
        let now = Instant::now();
        let mut blocked = counts(1);
        blocked[0].members.push(GroupMember {
            code: "clr-ABCD-EFGH".into(),
            name: None,
            role: GroupRole::Member,
            online: false,
            voice_channel_id: None,
            blocked: true,
        });
        for next in [&blocked[..], &[][..]] {
            for left in [false, true] {
                let mut c = open();
                c.draft = "mine".into();
                let message = page(&mut c).messages[0].clone();
                c.reply.select(&message);
                let (tx, rx) = oneshot::channel();
                c.begin(Request::Read(None), rx).unwrap();
                let mut chats = chats(c);
                chats.link.connect(Socket::Demo(vec![]));
                if left {
                    chats.open("group", "other", Access::Writable);
                }
                chats.roster_changed(&counts(0), next, now);
                assert!(tx.send(reply(None)).is_err());
                assert!(!chats.link.is_up());
                let kept = chats.all().find(|c| c.channel == "text");
                // Hidden people disappear at once. Your own words stay.
                match kept {
                    Some(c) => {
                        assert!(!next.is_empty());
                        assert!(matches!(c.state, State::Initial));
                        assert!(c.draft == "mine" && c.reply.target().is_none());
                    }
                    None => assert!(next.is_empty()),
                }
            }
        }
        let mut chats = chats(open());
        chats.roster_changed(&blocked, &blocked, now);
        assert!(chats.open.unwrap().state.page().is_some());
    }

    #[test]
    fn a_message_on_its_way_past_a_new_block_is_kept_as_unsent() {
        let mut c = open();
        c.draft = "hello".into();
        post(&mut c);
        c.hide_history();
        assert_eq!(
            unsent(&c),
            [("hello", Delivery::Failed(GroupError::Unavailable))]
        );
        assert!(matches!(c.state, State::Initial));
    }

    #[test]
    fn rising_unread_advances_latest_read_once_and_preserves_the_draft() {
        let mut c = open();
        c.draft = "unsent".into();
        let now = Instant::now();
        let mut c = roster_changed(c, 0, 1, now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        assert!(matches!(
            begin(&mut c, Request::Read(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), now);
        let c = roster_changed(roster_changed(c, 1, 1, now), 1, 0, now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now + REFRESH));
        assert_eq!(c.draft, "unsent");
    }

    #[test]
    fn linked_read_clears_stale_markers_without_replaying_the_draft() {
        let mut c = open();
        c.draft = "still typing".into();
        page(&mut c).messages[0].unread = Some(true);
        let now = Instant::now();
        let mut c = roster_changed(c, 1, 0, now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(reply(None), now);
        assert_eq!(due(&c, now), Some(now + REFRESH));
        assert_eq!(page(&mut c).first_unread(), None);
        assert_eq!(c.draft, "still typing");
    }

    #[test]
    fn pending_post_consumes_coalesced_hints_only_after_its_ack() {
        for count in [0, 1, 2] {
            let mut c = open();
            c.draft = "post".into();
            let (nonce, _) = post(&mut c);
            let now = Instant::now();
            let c = roster_changed(c, 0, 1, now);
            let mut c = roster_changed(c, 1, count, now);
            assert!(matches!(
                c.state,
                State::Pending {
                    request: Request::Send(_),
                    ..
                }
            ));
            assert_eq!(c.outbox.len(), 1);
            c.finish(answer(Some(&nonce), |m| m[0].unread = Some(true)), now);
            assert!(c.outbox.is_empty());
            let expected = if count != 1 { now } else { now + REFRESH };
            assert!(matches!(c.state, State::Ready { due, .. } if due == expected));
        }
    }

    #[test]
    fn refresh_during_a_send_survives_later_counts_without_replaying_the_post() {
        let mut c = open();
        c.draft = "send once".into();
        let (nonce, _) = post(&mut c);
        let mut chats = chats(c);
        let now = Instant::now();
        chats.roster_changed(&counts(0), &counts(1), now);
        chats.refresh_latest(now);
        chats.roster_changed(&counts(1), &counts(0), now);
        let mut c = chats.open.unwrap();
        c.finish(reply(Some(&nonce)), now);
        assert!(c.outbox.is_empty() && c.chosen().is_none());
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        assert!(matches!(
            begin(&mut c, Request::Refresh(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now + REFRESH));
    }

    #[test]
    fn a_refresh_shows_edits_and_deletions_at_equal_counts_and_keeps_the_draft() {
        let mut c = open();
        page(&mut c).scroll.show("old");
        c.draft = "keep typing".into();
        let editor = c.editor;
        let mut chats = chats(c);
        for deleted in [false, true] {
            let now = Instant::now();
            chats.roster_changed(&counts(0), &counts(0), now);
            let c = chats.open.as_ref().unwrap();
            assert!(!matches!(c.state, State::Ready { due, .. } if due <= now));
            chats.refresh_latest(now);
            let c = chats.open.as_mut().unwrap();
            assert!(matches!(c.state, State::Ready { due, .. } if due == now));
            assert!(matches!(
                begin(c, Request::Refresh(None)),
                Some(GroupCommand::History { before: None, .. })
            ));
            let edited = answer(None, |messages| {
                messages[0].body = "updated".into();
                messages[0].revision = Some(1);
                messages.retain(|_| !deleted);
            });
            c.finish(edited, now);
            let shown = page(c).messages.first().map(|m| m.body.as_str());
            assert_eq!(shown, (!deleted).then_some("updated"));
            assert!(!page(c).scroll.at_end());
            assert!(matches!(c.state, State::Ready { due, .. } if due == now + REFRESH));
            assert_eq!((c.draft.as_str(), c.editor), ("keep typing", editor));
        }
    }

    #[test]
    fn roster_hints_refresh_expanded_history_but_skip_archives_and_searches() {
        for request in [
            Request::Read(Some("old".into())),
            Request::Search("game".into(), None),
            Request::Read(None),
        ] {
            let mut c = open();
            let archive = matches!(request, Request::Read(None));
            let expanded = matches!(request, Request::Read(Some(_)));
            let groups = |n| if archive { archived(n) } else { counts(n) };
            if archive {
                c.access = Access::Archive;
            }
            begin(&mut c, request).unwrap();
            let mut chats = chats(c);
            let now = Instant::now();
            chats.roster_changed(&groups(0), &groups(1), now);
            chats.refresh_latest(now);
            chats.open.as_mut().unwrap().finish(reply(None), now);
            chats.roster_changed(&groups(1), &groups(2), now);
            chats.refresh_latest(now);
            let c = chats.open.unwrap();
            let expected = if expanded { now } else { now + REFRESH };
            assert!(matches!(c.state, State::Ready { due, .. } if due == expected));
        }
    }

    #[test]
    fn access_loss_retires_a_pending_answer_and_moving_on_does_not() {
        let now = Instant::now();
        let mut c = open();
        let (tx, rx) = oneshot::channel();
        c.begin(Request::Read(None), rx).unwrap();
        let mut chats = chats(c);
        chats.open("group", "other", Access::Writable);
        assert!(chats.showing("group", "other"));
        tx.send(reply(None)).unwrap();
        assert!(chats.kept[0].take_reply(now));
        // "other" is not in the roster any more, and then nothing is.
        chats.reconcile(&counts(0));
        assert!(chats.open.is_none() && chats.kept.len() == 1);
        let (tx, rx) = oneshot::channel();
        chats.kept[0].begin(Request::Read(None), rx).unwrap();
        chats.reconcile(&[]);
        assert!(chats.kept.is_empty());
        assert!(tx.send(reply(None)).is_err());
    }

    #[test]
    fn a_recording_outlives_a_conversation_that_the_server_refuses() {
        let store = super::super::demo::Profile::new("refused");
        let wire = Wire {
            store: &store,
            runtime: None,
            primary: None,
        };
        let mut chats = chats(open());
        let chat = chats.open.as_mut().unwrap();
        let nonce = chat.files.record().unwrap();
        let file = MediaFile {
            kind: clarity_protocol::MediaKind::Video,
            name: "Screen recording.webm".into(),
            bytes: vec![1; 9].into(),
            milliseconds: 1_000,
            sides: None,
            waveform: None,
            still: None,
        };
        chat.files.recorded_screen(&nonce, (file, None));
        chat.state = State::Denied(GroupError::Forbidden);
        let (ctx, now) = (egui::Context::default(), Instant::now());
        chats.drive(&ctx, &wire, &mut Playing::default(), now);
        assert!(chats.has_recording());
        let (home, file) = chats.take_unseen().unwrap();
        assert_eq!((home.nonce, file.bytes.len()), (nonce, 9));
        assert!(!chats.has_recording());
    }

    #[test]
    fn preference_refresh_keeps_the_conversation_and_its_draft() {
        let mut c = open();
        c.draft = "still typing".into();
        let editor = c.editor;
        let mut chats = chats(c);
        let now = Instant::now();
        chats.roster_changed(
            &roster(2, NotificationMode::All),
            &roster(2, NotificationMode::Muted),
            now,
        );
        let c = chats.open.unwrap();
        assert!(c.draft == "still typing" && c.editor == editor);
        assert!(c.state.page().is_some());
    }

    #[test]
    fn drafts_limit_utf8_bytes_and_forbid_control_codes() {
        assert!(valid(&"é".repeat(1536)));
        assert!(!valid(&"é".repeat(1537)));
        assert!(!valid(" \n\t"));
        assert!(!valid("text\0"));
        assert!(valid("hi\n\tfriend"));
    }
}
