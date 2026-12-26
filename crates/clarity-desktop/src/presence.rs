//! The background presence connection for the GUI.
//!
//! [`PresenceLink`] owns a tokio runtime and a [`PresenceSession`], bridging its
//! async events onto the egui thread: each event is forwarded through a plain
//! channel and a repaint is requested, so the sync render loop can drain them
//! into [`PresenceView`] without blocking. Subscriptions track the contact list.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use clarity_client::presence::{
    HostingAnnouncement, PresenceConfig, PresenceEvent, PresenceSession, PresenceState,
};
use clarity_identity::{Contacts, Store};

#[cfg(any(windows, test))]
use crate::names::Names;
use crate::state::PresenceView;

/// Off has no local identity. Bound owns the server and public key for
/// which the current presence link was attempted, even on startup failure.
/// Identity removal returns to Off. Rotation and server edits replace the
/// binding. Renames, failed saves and repeated frames preserve the link.
/// A room can be announced only through its original server.
#[derive(Default)]
pub enum Binding {
    #[default]
    Off,
    Bound {
        server: String,
        key: [u8; 32],
    },
}

impl Binding {
    pub fn update(&mut self, server: &str, identity: Option<&clarity_identity::Identity>) -> bool {
        let Some(identity) = identity else {
            return !matches!(std::mem::take(self), Self::Off);
        };
        let key = identity.public_key();
        if matches!(self, Self::Bound { server: old, key: previous } if old == server && *previous == key)
        {
            return false;
        }
        *self = Self::Bound {
            server: server.to_owned(),
            key,
        };
        true
    }

    pub fn accepts_room(&self, room_server: Option<&str>) -> bool {
        matches!(self, Self::Bound { server, .. } if Some(server.as_str()) == room_server)
    }
}

pub struct PresenceLink {
    session: PresenceSession,
    incoming: Receiver<PresenceEvent>,
    /// What the session reported last. [`PresenceView::link`] is what the pages show.
    state: PresenceState,
    /// The codes currently subscribed, so [`sync`](Self::sync) only resubscribes
    /// when the contact set actually changes.
    subscribed: Vec<String>,
    /// What friends call this person, as last sent.
    named: Option<String>,
    /// The room id this link last announced. The server keeps an announced
    /// room's viewer count and sharing state current on its own, so one
    /// announcement per room is enough; a new link starts with none.
    announced: Option<String>,
}

impl Drop for PresenceLink {
    fn drop(&mut self) {
        self.session.retire();
    }
}

impl PresenceLink {
    /// Starts a presence connection for the store's identity on the given
    /// runtime. Returns `None` when there is no identity or the server URL
    /// cannot be parsed — presence is best-effort and never blocks the UI.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        store: &Store,
    ) -> Option<Self> {
        let identity = store.identity.as_ref()?;
        let (url, origin) = presence_endpoint(&store.settings.signaling_server)?;

        let signing_identity = identity.clone();
        let config = PresenceConfig {
            url,
            origin,
            public_key: identity.public_key().to_vec(),
            sign: Arc::new(move |message: &[u8]| signing_identity.sign(message)),
        };

        let (session, mut events) = {
            let _guard = runtime.enter();
            PresenceSession::connect(config)
        };

        let (forward, incoming) = channel();
        let repaint = ctx.clone();
        runtime.spawn(async move {
            while let Some(event) = events.recv().await {
                if forward.send(event).is_err() {
                    break;
                }
                repaint.request_repaint();
            }
        });

        let mut link = Self {
            session,
            incoming,
            state: PresenceState::Connecting,
            subscribed: Vec::new(),
            named: None,
            announced: None,
        };
        link.sync(contact_codes(store), identity.display_name());
        Some(link)
    }

    /// The room id last announced, if any.
    pub fn announced(&self) -> Option<&str> {
        self.announced.as_deref()
    }

    /// Announces the room being hosted now (or `None` when it ends), so
    /// mutually-added friends see it in their "Live now". The announcement
    /// carries the presenter secret so the server can verify this app hosts
    /// the room it claims.
    pub fn announce(&mut self, hosting: Option<HostingAnnouncement>) {
        self.announced = hosting.as_ref().map(|hosting| hosting.room.room_id.clone());
        self.session.announce(hosting);
    }

    /// Tries a lost connection again now.
    pub fn hurry(&self) {
        self.session.hurry();
    }

    /// The server says this, instead of a real one.
    #[cfg(test)]
    pub fn hears(&mut self, event: PresenceEvent) {
        let (tell, incoming) = channel();
        tell.send(event).expect("it waits there");
        self.incoming = incoming;
    }

    /// Drains pending presence events into `view`. Cheap to call every frame.
    /// True when the server answered on a new connection.
    pub fn pump(
        &mut self,
        ctx: &egui::Context,
        view: &mut PresenceView,
        mut started: impl FnMut(&str, &str),
    ) -> bool {
        let mut answered = false;
        while let Ok(event) = self.incoming.try_recv() {
            match event {
                PresenceEvent::State(state) => {
                    self.state = state;
                    answered |= state == PresenceState::Connected;
                }
                PresenceEvent::Ready { code } => view.self_code = Some(code),
                PresenceEvent::Snapshot(friends) => {
                    view.friends = friends
                        .into_iter()
                        .map(|friend| (friend.code.clone(), friend))
                        .collect();
                }
                PresenceEvent::Update(friend) => {
                    if let Some(next) = &friend.hosting
                        && next.sharing_state == clarity_protocol::SharingState::Live
                        && !view
                            .friends
                            .get(&friend.code)
                            .and_then(|f| f.hosting.as_ref())
                            .is_some_and(|old| {
                                old.room_id == next.room_id
                                    && old.sharing_state != clarity_protocol::SharingState::Idle
                            })
                    {
                        started(&friend.code, &next.room_id);
                    }
                    view.friends.insert(friend.code.clone(), friend);
                }
                PresenceEvent::Requests { codes, names } => {
                    (view.requests, view.request_names) = (codes, names);
                }
            }
        }
        if let Some(left) = view.follow(self.state, Instant::now()) {
            ctx.request_repaint_after(left);
        }
        answered
    }

    /// Ensures the subscription matches `codes` (the current contacts) and
    /// friends see `name`.
    pub fn sync(&mut self, mut codes: Vec<String>, name: &str) {
        codes.sort();
        codes.dedup();
        if codes != self.subscribed || self.named.as_deref() != Some(name) {
            self.session.subscribe(codes.clone(), name);
            self.subscribed = codes;
            self.named = Some(name.to_owned());
        }
    }
}

/// What to call a friend in the notice that they started to share. `None` unless the user asked to
/// hear about them.
#[cfg(any(windows, test))]
pub fn live_notice<'a>(store: &Store, names: Names<'a>, code: &'a str) -> Option<&'a str> {
    let settings = &store.settings;
    let wanted = settings.notify_favorites && settings.favorites.iter().any(|pin| pin == code);
    (wanted && names.is_contact(code)).then(|| names.of(code))
}

/// Takes over what presence says about contacts. `true` when that is worth
/// saving.
///
/// The server only reveals a friend once both sides added each other, so a
/// sighting is the confirmation that a request waits for. The web client does
/// the same in `confirmSeenContacts`. A request goes out as part of the list
/// of friends, which the server always has while the connection works.
pub fn learn(contacts: &mut Contacts, view: &PresenceView) -> bool {
    let mut news = view.told() && contacts.mark_sent();
    for (code, friend) in &view.friends {
        if contacts.pending().any(|contact| contact.code == *code) {
            contacts.confirm(code);
            news = true;
        }
        if let Some(name) = &friend.name {
            news |= contacts.learn_name(code, name);
        }
    }
    news
}

pub fn contact_codes(store: &Store) -> Vec<String> {
    store.contacts.iter().map(|c| c.code.clone()).collect()
}

/// Derives the presence WebSocket URL and Origin header from the configured
/// signaling server (an `http`/`https` base URL).
pub(crate) fn presence_endpoint(server: &str) -> Option<(String, String)> {
    let origin = server.trim().trim_end_matches('/').to_owned();
    let ws = match origin.split_once("://") {
        Some(("https", rest)) => format!("wss://{rest}"),
        Some(("http", rest)) => format!("ws://{rest}"),
        _ => return None,
    };
    Some((format!("{ws}/api/v1/presence"), origin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_identity::Identity;

    #[test]
    fn a_notice_calls_a_friend_by_the_name_they_share_and_comes_only_for_pinned_ones() {
        let mut store = crate::groups::demo::Profile::new("notice");
        let [mara, dan, ren] = ["clr-MARA-MARA", "clr-DANI-DANI", "clr-RENR-RENR"];
        // Added by code alone, which stores the code as the name.
        store.contacts.add(mara, mara, ren).unwrap();
        store.contacts.add(dan, "Dan", ren).unwrap();
        store.settings.notify_favorites = true;
        store.settings.favorites = [mara, ren].map(Into::into).into();
        let shared = [clarity_protocol::SharedName {
            code: mara.into(),
            name: "Captain".into(),
        }];
        let notice = |store: &Store, code| {
            let names = Names::new(&store.contacts, &[]).with_listed(&shared);
            live_notice(store, names, code).map(str::to_owned)
        };
        assert_eq!(notice(&store, mara).as_deref(), Some("Captain"));
        assert_eq!(notice(&store, dan), None, "not pinned");
        assert_eq!(notice(&store, ren), None, "no contact any more");
        store.settings.notify_favorites = false;
        assert_eq!(notice(&store, mara), None);
    }

    #[test]
    fn a_sighting_confirms_a_friend_and_brings_the_name_they_chose() {
        const MARA: &str = "clr-MARA-MARA";
        let mut contacts = Contacts::default();
        contacts.add(MARA, MARA, "clr-MEME-MEME").unwrap();
        let friend = |name: Option<&str>| clarity_protocol::FriendPresence {
            code: MARA.into(),
            name: name.map(Into::into),
            online: true,
            hosting: None,
            last_seen_seconds_ago: None,
        };
        let mut view = PresenceView::default();
        assert!(!learn(&mut contacts, &view), "nobody seen yet");
        // Somebody with an older app has no name to tell.
        view.friends.insert(MARA.into(), friend(None));
        assert!(learn(&mut contacts, &view));
        assert_eq!(contacts.pending().count(), 0);
        assert!(!learn(&mut contacts, &view), "saved once, not every frame");
        view.friends.insert(MARA.into(), friend(Some("Captain")));
        assert!(learn(&mut contacts, &view));
        assert_eq!(contacts.shared_name_of(MARA), Some("Captain"));
        // An answer without a name says nothing about it.
        view.friends.insert(MARA.into(), friend(None));
        assert!(!learn(&mut contacts, &view));
        assert_eq!(contacts.shared_name_of(MARA), Some("Captain"));
        // Somebody who is no contact any more stays out.
        contacts.remove(MARA);
        view.friends.insert(MARA.into(), friend(Some("Captain")));
        assert!(!learn(&mut contacts, &view) && contacts.is_empty());
    }

    /// Nothing else would draw it then, because the next try can take long to fail.
    #[test]
    fn a_lost_connection_draws_the_window_again_when_it_starts_to_count() {
        let profile = crate::groups::demo::Profile::new("lost");
        let ctx = egui::Context::default();
        // Nobody runs what is started in it, so nothing goes out.
        let idle = tokio::runtime::Builder::new_current_thread().build();
        let idle = idle.expect("a runtime");
        let mut link = PresenceLink::start(idle.handle(), &ctx, &profile).expect("a link");
        let mut view = PresenceView::default();
        let mut wakes = |state| {
            link.hears(PresenceEvent::State(state));
            crate::ui::testing::wakes(&ctx, || {
                link.pump(&ctx, &mut view, |_, _| {});
            })
        };
        assert_eq!(wakes(PresenceState::Connected), None);
        let left = wakes(PresenceState::Reconnecting).expect("one more frame");
        assert!(left <= crate::live::Live::MOMENT, "{left:?}");
    }

    #[test]
    fn a_request_goes_out_with_the_next_connection() {
        const DANI: &str = "clr-DANI-DANI";
        let start = Instant::now();
        let mut contacts = Contacts::default();
        let mut view = PresenceView::default();
        let mut follow = |contacts: &mut Contacts, state| {
            view.follow(state, start);
            let news = learn(contacts, &view);
            (news, contacts.iter().filter(|c| c.unsent).count())
        };
        contacts.add(DANI, "Dan", "clr-MEME-MEME").unwrap();
        assert_eq!(follow(&mut contacts, PresenceState::Connecting), (false, 1));
        assert_eq!(follow(&mut contacts, PresenceState::Connected), (true, 0));
        assert_eq!(follow(&mut contacts, PresenceState::Connected), (false, 0));
        // Lost a moment ago, which nothing on the screen shows yet.
        contacts.remove(DANI);
        contacts.add(DANI, "Dan", "clr-MEME-MEME").unwrap();
        let lost = follow(&mut contacts, PresenceState::Reconnecting);
        assert_eq!(lost, (false, 1));
        assert!(view.link.connected());
    }

    #[test]
    fn only_committed_rotation_or_a_different_server_replaces_a_binding() {
        let mut binding = Binding::default();
        let mut saved = Identity::create("Test", "device").unwrap();
        assert!(!binding.update("a", None));
        assert!(!binding.accepts_room(Some("a")));
        assert!(binding.update("a", Some(&saved)));
        saved.set_display_name("Renamed");
        assert!(!binding.update("a", Some(&saved)));
        let mut draft = saved.clone();
        draft.rotate().unwrap();
        // A failed save leaves the store pointing to the original key.
        assert!(!binding.update("a", Some(&saved)));
        assert!(binding.update("a", Some(&draft)));
        assert!(binding.accepts_room(Some("a")));
        assert!(binding.update("b", Some(&draft)));
        assert!(!binding.accepts_room(Some("a")));
        assert!(!binding.accepts_room(None));
        assert!(binding.accepts_room(Some("b")));
        assert!(binding.update("b", None));
        assert!(!binding.accepts_room(Some("b")));
    }
}
