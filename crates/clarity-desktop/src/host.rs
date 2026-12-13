//! The hosted room's lifecycle as one machine: [`HostPhase`], the [`Share`]
//! inside an open room, and [`PresenterView::on`], the only place either
//! changes. `crate::presenter` feeds it session and picker events and performs
//! the [`HostEffect`] each returns; the Room screen only reads it.

use std::collections::HashMap;

use clarity_protocol::SharingState;

use crate::state::{BitrateHistory, ChatMessage, JoinRequest, RoomCountdown, ViewerCard};

/// Where the hosted room stands.
///
/// ```text
/// Creating --opened-->        Open { share: Idle, closing: false }
/// Creating --ended-->         Ended { opened: false }   the room was never created
/// Open     --close-->         Open { closing: true }    CloseRoom sent; share, pick and admission stop
/// Open     --ended-->         Ended { opened: true }
/// ```
///
/// `Ended` is terminal and ignores every event, so a late picker result or
/// share failure cannot overwrite the end reason. Leaving (or dismissing an
/// ended room) drops the whole session rather than passing through here.
pub enum HostPhase {
    Creating,
    Open(OpenRoom),
    Ended { end: HostEnd, opened: bool },
}

/// An open room: its link, what it shares, and who is waiting at the door.
pub struct OpenRoom {
    pub room_id: String,
    pub viewer_url: String,
    /// The room's presenter secret, proving hosting announcements to the
    /// presence channel. Never rendered.
    pub presenter_secret: secrecy::SecretString,
    pub share: Share,
    /// "Close room" was pressed; the session ends once the server confirms
    /// (or the wait times out).
    pub closing: bool,
    /// The signaling connection dropped and is being re-established.
    pub reconnecting: bool,
    /// Viewers waiting for approval, oldest first.
    pub requests: Vec<JoinRequest>,
    /// The last picker ticket issued, so each pick gets a fresh one.
    last_ticket: u64,
}

/// What the open room shares, as far as this app knows.
///
/// ```text
/// Idle | Live        --share-->                      Picking { prior, ticket: new }   the picker opens
/// Picking { t }      --picked t-->                   Starting { prior }               StartShare sent
/// Picking { t }      --pick failed t | cancel-->     prior                            (failure → notice)
/// Picking            --picked other ticket-->        unchanged                        the source is dropped
/// Picking { prior }  --sharing s-->                  Picking { prior: s }             the picker stays open
/// Picking { prior }  --stop-->                       prior                            StopShare sent unless prior is Idle
/// Picking { Live }   --pause-->                      Live                             PauseShare sent
/// Starting { prior } --share failed-->               prior                            (notice)
/// Starting | Idle | Live | Paused --sharing s-->     s
/// Live | Starting --pause--> PauseShare · Paused --resume--> ResumeShare
/// Live | Paused | Starting --stop--> StopShare       (the session's sharing update moves the state)
/// ```
///
/// Losing the current capture sends Sharing(Idle) followed by CaptureLost.
/// Its notice offers a replacement. A pick already in flight keeps its ticket.
/// Invariant: a picker result starts sharing only while the share is still
/// `Picking` with that result's ticket. Stop, Pause, Close and the room ending
/// all leave `Picking`, so a pick that lands after any of them is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Idle,
    /// A picker is open, or its chosen source is opening. `prior` is what the
    /// room keeps showing meanwhile.
    Picking {
        prior: SharingState,
        ticket: u64,
    },
    /// The source was handed to the session; its sharing update is due.
    Starting {
        prior: SharingState,
    },
    Live,
    Paused,
}

impl Share {
    fn from_sharing(sharing: SharingState) -> Self {
        match sharing {
            SharingState::Idle => Share::Idle,
            SharingState::Live => Share::Live,
            SharingState::Paused => Share::Paused,
        }
    }

    /// What viewers see right now: a pick in progress keeps the prior state.
    pub fn sharing(self) -> SharingState {
        match self {
            Share::Idle => SharingState::Idle,
            Share::Live => SharingState::Live,
            Share::Paused => SharingState::Paused,
            Share::Picking { prior, .. } | Share::Starting { prior } => prior,
        }
    }

    /// A pick is in progress (the picker is open, or its source is starting).
    pub fn busy(self) -> bool {
        matches!(self, Share::Picking { .. } | Share::Starting { .. })
    }
}

/// How a hosted room ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEnd {
    /// Closed by "Close room", or by the server on the presenter's behalf.
    Closed,
    /// "Close room" was sent but the server never confirmed it.
    CloseUnconfirmed,
    Expired,
    /// The session detached without closing; the room stays resumable.
    Left,
    /// The room could not be created, or the session failed; the message
    /// says why.
    Failed(String),
}

impl HostEnd {
    /// The ended stage's headline.
    pub fn headline(&self, opened: bool) -> &'static str {
        match (self, opened) {
            (_, false) => "Couldn't open the room",
            (HostEnd::CloseUnconfirmed, true) => "The room may still be open",
            (_, true) => "The room has ended",
        }
    }

    /// One calm sentence under the headline.
    pub fn detail(&self) -> &str {
        match self {
            HostEnd::Closed => "The room was closed.",
            HostEnd::CloseUnconfirmed => {
                "The server didn't confirm the close; the room may stay open until it expires."
            }
            HostEnd::Expired => "The room expired.",
            HostEnd::Left => "You left the room.",
            HostEnd::Failed(message) => message,
        }
    }
}

/// What reaches the machine: session reports and the user's share controls.
pub enum HostEvent {
    Opened {
        room_id: String,
        viewer_url: String,
        presenter_secret: secrecy::SecretString,
    },
    Sharing(SharingState),
    ShareFailed(String),
    CaptureLost(&'static str),
    Reconnecting(bool),
    JoinRequested(JoinRequest),
    /// A join request was answered, withdrawn, or became a viewer.
    RequestGone(String),
    Ended(HostEnd),
    /// "Share my screen" or "Change source".
    Share,
    /// The app's own picker (Windows) was dismissed without a choice. A
    /// system picker can't be dismissed from here; "Cancel" sends `Stop`.
    #[cfg_attr(not(windows), allow(dead_code))]
    CancelPick,
    /// A picker finished: `Ok` holds a source ready to share.
    Picked {
        ticket: u64,
        result: Result<(), String>,
    },
    Stop,
    Pause,
    Resume,
    Close,
}

/// What the shell must do after a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostEffect {
    None,
    /// Open the capture picker; its result comes back as `Picked` with this
    /// ticket.
    Pick(u64),
    /// Hand the picked source to the session.
    StartShare,
    /// The pick is stale: release its source without sharing it.
    Discard,
    StopShare,
    PauseShare,
    ResumeShare,
    CloseRoom,
}

/// State of the local presenter session, when this app hosts the room.
/// Written only through [`on`](Self::on) (plus the per-viewer cards and chat,
/// which carry no lifecycle), read by the Room screen.
pub struct PresenterView {
    pub pointer: Pointer,
    pub receipt: Receipt,
    pub phase: HostPhase,
    /// The last share error, shown beside the status until the next share.
    /// Kept apart from the phase: an error never changes where the room is.
    pub notice: Option<String>,
    pub countdown: Option<RoomCountdown>,
    /// A local preview of the captured screen: the newest frame, uploaded as a
    /// texture by `crate::presenter`, and its pixel size.
    pub texture: Option<egui::TextureHandle>,
    pub frame_size: Option<(u32, u32)>,
    /// Last measurement from this live share, cleared on sharing updates.
    pub audio: Option<clarity_client::OutgoingAudio>,
    pub viewers: HashMap<String, ViewerCard>,
    pub messages: Vec<ChatMessage>,
    /// Total outgoing bitrate over the last minute, for the sparkline.
    pub bitrate_history: BitrateHistory,
    /// The configured encoder ceiling in kbps; a viewer whose `target_kbps`
    /// sits below it has been downshifted by the rate controller.
    pub target_ceiling_kbps: u32,
}

impl PresenterView {
    /// A room being created.
    pub fn creating(target_ceiling_kbps: u32) -> Self {
        Self {
            pointer: Pointer::Enabled,
            receipt: Receipt::Waiting,
            phase: HostPhase::Creating,
            notice: None,
            countdown: None,
            texture: None,
            frame_size: None,
            audio: None,
            viewers: HashMap::new(),
            messages: Vec::new(),
            bitrate_history: BitrateHistory::default(),
            target_ceiling_kbps,
        }
    }

    /// The single transition function. Returns what the shell must do.
    pub fn on(&mut self, event: HostEvent) -> HostEffect {
        let open = match &mut self.phase {
            HostPhase::Ended { .. } => {
                // Terminal. A stale pick still owns a source to release.
                return match event {
                    HostEvent::Picked { result: Ok(()), .. } => HostEffect::Discard,
                    _ => HostEffect::None,
                };
            }
            HostPhase::Creating => {
                match event {
                    HostEvent::Opened {
                        room_id,
                        viewer_url,
                        presenter_secret,
                    } => {
                        self.phase = HostPhase::Open(OpenRoom {
                            room_id,
                            viewer_url,
                            presenter_secret,
                            share: Share::Idle,
                            closing: false,
                            reconnecting: false,
                            requests: Vec::new(),
                            last_ticket: 0,
                        });
                    }
                    HostEvent::Ended(end) => self.end(end, false),
                    // A share before the room opens (the synthetic dev aid
                    // shares on open) lands once `Opened` has.
                    HostEvent::ShareFailed(message) => self.notice = Some(message),
                    HostEvent::Picked { result: Ok(()), .. } => return HostEffect::Discard,
                    _ => {}
                }
                return HostEffect::None;
            }
            HostPhase::Open(open) => open,
        };

        match event {
            HostEvent::Opened { .. } => HostEffect::None,
            HostEvent::Sharing(sharing) => {
                self.audio = None;
                open.share = match open.share {
                    Share::Picking { ticket, .. } => Share::Picking {
                        prior: sharing,
                        ticket,
                    },
                    _ => Share::from_sharing(sharing),
                };
                if sharing == SharingState::Live && !open.share.busy() {
                    self.notice = None;
                }
                HostEffect::None
            }
            HostEvent::CaptureLost(message) => {
                self.notice = Some(message.to_owned());
                HostEffect::None
            }
            HostEvent::ShareFailed(message) => {
                if let Share::Starting { prior } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                self.notice = Some(message);
                HostEffect::None
            }
            HostEvent::Reconnecting(reconnecting) => {
                open.reconnecting = reconnecting;
                HostEffect::None
            }
            HostEvent::JoinRequested(request) => {
                if !open.requests.iter().any(|r| r.peer_id == request.peer_id) {
                    open.requests.push(request);
                }
                HostEffect::None
            }
            HostEvent::RequestGone(peer_id) => {
                open.requests.retain(|r| r.peer_id != peer_id);
                HostEffect::None
            }
            HostEvent::Ended(end) => {
                self.end(end, true);
                HostEffect::None
            }
            HostEvent::Share => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    Share::Idle | Share::Live => {
                        open.last_ticket += 1;
                        let ticket = open.last_ticket;
                        open.share = Share::Picking {
                            prior: open.share.sharing(),
                            ticket,
                        };
                        self.notice = None;
                        HostEffect::Pick(ticket)
                    }
                    // Already picking (a double click), or paused: a source
                    // change from pause is not offered.
                    _ => HostEffect::None,
                }
            }
            HostEvent::CancelPick => {
                if let Share::Picking { prior, .. } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                HostEffect::None
            }
            HostEvent::Picked { ticket, result } => match (open.share, result) {
                (
                    Share::Picking {
                        prior,
                        ticket: current,
                    },
                    Ok(()),
                ) if current == ticket => {
                    open.share = Share::Starting { prior };
                    HostEffect::StartShare
                }
                (
                    Share::Picking {
                        prior,
                        ticket: current,
                    },
                    Err(message),
                ) if current == ticket => {
                    open.share = Share::from_sharing(prior);
                    self.notice = Some(message);
                    HostEffect::None
                }
                (_, Ok(())) => HostEffect::Discard,
                (_, Err(_)) => HostEffect::None,
            },
            HostEvent::Stop => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    Share::Idle => HostEffect::None,
                    Share::Picking { prior, .. } => {
                        open.share = Share::from_sharing(prior);
                        if prior == SharingState::Idle {
                            HostEffect::None
                        } else {
                            HostEffect::StopShare
                        }
                    }
                    Share::Starting { .. } | Share::Live | Share::Paused => HostEffect::StopShare,
                }
            }
            HostEvent::Pause => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    // A starting share goes live first; the pause follows it.
                    Share::Live | Share::Starting { .. } => HostEffect::PauseShare,
                    Share::Picking {
                        prior: SharingState::Live,
                        ..
                    } => {
                        open.share = Share::Live;
                        HostEffect::PauseShare
                    }
                    _ => HostEffect::None,
                }
            }
            HostEvent::Resume => {
                if !open.closing && open.share == Share::Paused {
                    HostEffect::ResumeShare
                } else {
                    HostEffect::None
                }
            }
            HostEvent::Close => {
                if open.closing {
                    return HostEffect::None;
                }
                open.closing = true;
                if let Share::Picking { prior, .. } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                open.requests.clear();
                HostEffect::CloseRoom
            }
        }
    }

    /// Enters the terminal phase, dropping everything only an open room has.
    fn end(&mut self, end: HostEnd, opened: bool) {
        self.phase = HostPhase::Ended { end, opened };
        self.countdown = None;
        self.viewers.clear();
    }

    /// The open room, unless it is creating or has ended.
    pub fn open(&self) -> Option<&OpenRoom> {
        match &self.phase {
            HostPhase::Open(open) => Some(open),
            _ => None,
        }
    }

    /// The room is still running (creating or open), so a new session must
    /// not replace it.
    pub fn running(&self) -> bool {
        !matches!(self.phase, HostPhase::Ended { .. })
    }

    /// The ticket of the pick in progress, while its picker is open.
    pub fn picking_ticket(&self) -> Option<u64> {
        match self.open()?.share {
            Share::Picking { ticket, .. } => Some(ticket),
            _ => None,
        }
    }

    /// The action offered when a source must be picked after a capture notice.
    pub fn idle_action(&self) -> &'static str {
        if self.notice.is_some() {
            "Choose another source"
        } else {
            "Share my screen"
        }
    }

    /// What viewers see; `None` unless the room is open.
    pub fn sharing(&self) -> Option<SharingState> {
        self.open().map(|open| open.share.sharing())
    }

    /// Chat reaches the room only while it is open and not closing.
    pub fn can_chat(&self) -> bool {
        self.open().is_some_and(|open| !open.closing)
    }

    pub fn connected_viewers(&self) -> usize {
        self.viewers.values().filter(|v| v.connected).count()
    }

    /// The short status line beside the room's title.
    pub fn status(&self) -> &'static str {
        match &self.phase {
            HostPhase::Creating => "Creating room…",
            HostPhase::Ended {
                end: HostEnd::CloseUnconfirmed,
                ..
            } => "Close not confirmed",
            HostPhase::Ended { opened: false, .. } => "Couldn't open",
            HostPhase::Ended { .. } => "Room ended",
            HostPhase::Open(open) if open.closing => "Closing the room…",
            HostPhase::Open(open) => match open.share {
                Share::Idle => "Room open — not sharing",
                Share::Picking { .. } => "Choose what to share…",
                Share::Starting { .. } => "Starting your share…",
                Share::Live => "Sharing your screen",
                Share::Paused => "Sharing paused",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_view() -> PresenterView {
        let mut view = PresenterView::creating(12_000);
        view.on(HostEvent::Opened {
            room_id: "ROOM1234".to_owned(),
            viewer_url: "https://clarity.example/r/ROOM1234#k".to_owned(),
            presenter_secret: secrecy::SecretString::from("secret".to_owned()),
        });
        view
    }

    fn share(view: &PresenterView) -> Share {
        view.open().expect("room is open").share
    }

    /// Opens the picker and returns its ticket.
    fn pick(view: &mut PresenterView) -> u64 {
        match view.on(HostEvent::Share) {
            HostEffect::Pick(ticket) => ticket,
            other => panic!("expected a pick, got {other:?}"),
        }
    }

    fn request(peer_id: &str) -> JoinRequest {
        JoinRequest {
            peer_id: peer_id.to_owned(),
            name: None,
            friend_code: None,
        }
    }

    #[test]
    fn losing_a_source_offers_a_replacement_in_the_same_room() {
        let mut view = open_view();
        view.on(HostEvent::Sharing(SharingState::Live));
        view.on(HostEvent::Sharing(SharingState::Idle));
        view.on(HostEvent::CaptureLost("The shared window closed."));
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.idle_action(), "Choose another source");
        assert_eq!(view.notice.as_deref(), Some("The shared window closed."));
        let ticket = pick(&mut view);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
        assert!(view.notice.is_none());
    }

    #[test]
    fn a_created_room_opens_idle() {
        let view = open_view();
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.status(), "Room open — not sharing");
        assert!(view.running());
        assert!(view.can_chat());
    }

    #[test]
    fn a_room_that_fails_to_open_ends_unopened() {
        let mut view = PresenterView::creating(12_000);
        view.on(HostEvent::Ended(HostEnd::Failed("no server".to_owned())));
        assert!(matches!(view.phase, HostPhase::Ended { opened: false, .. }));
        assert!(!view.running());
        assert!(!view.can_chat());
    }

    #[test]
    fn share_picks_then_starts_then_goes_live() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(
            share(&view),
            Share::Picking {
                prior: SharingState::Idle,
                ticket
            }
        );
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
        assert_eq!(
            share(&view),
            Share::Starting {
                prior: SharingState::Idle
            }
        );
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
        assert_eq!(view.status(), "Sharing your screen");
    }

    #[test]
    fn a_double_click_on_share_opens_one_picker() {
        let mut view = open_view();
        pick(&mut view);
        assert_eq!(view.on(HostEvent::Share), HostEffect::None);
    }

    #[test]
    fn a_pick_after_stop_never_starts_sharing() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        // Change source, then Stop while the picker is still open.
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::StopShare);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert_eq!(share(&view), Share::Idle);
    }

    #[test]
    fn cancelling_a_first_pick_sends_nothing_and_drops_the_late_pick() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        assert_eq!(share(&view), Share::Idle);
    }

    #[test]
    fn a_pick_after_pause_never_starts_sharing() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket: first,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Pause), HostEffect::PauseShare);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(share(&view), Share::Paused);
    }

    #[test]
    fn a_dismissed_picker_returns_to_the_prior_share() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket: first,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        pick(&mut view);
        view.on(HostEvent::CancelPick);
        assert_eq!(share(&view), Share::Live);
    }

    #[test]
    fn a_failed_pick_returns_to_the_prior_share_with_a_notice() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Err("Screen capture did not start: cancelled".to_owned()),
        });
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(
            view.notice.as_deref(),
            Some("Screen capture did not start: cancelled")
        );
        // The next share clears it.
        pick(&mut view);
        assert_eq!(view.notice, None);
    }

    #[test]
    fn a_failed_start_returns_to_the_prior_share() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Ok(()),
        });
        view.on(HostEvent::ShareFailed("Sharing failed: busy".to_owned()));
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.notice.as_deref(), Some("Sharing failed: busy"));
    }

    #[test]
    fn a_sharing_update_while_picking_keeps_the_picker_open() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        // A signaling resume re-reports the room's state mid-pick.
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert_eq!(
            share(&view),
            Share::Picking {
                prior: SharingState::Idle,
                ticket
            }
        );
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
    }

    #[test]
    fn closing_disables_share_controls_and_keeps_sharing_truthful() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Close), HostEffect::CloseRoom);
        assert_eq!(view.status(), "Closing the room…");
        assert!(!view.can_chat());
        assert_eq!(view.on(HostEvent::Share), HostEffect::None);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        assert_eq!(view.on(HostEvent::Close), HostEffect::None);
        // The pick was invalidated by the close.
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        // Sharing events still land, but cannot reopen anything or
        // overwrite the closing status.
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.status(), "Closing the room…");
    }

    #[test]
    fn a_late_picker_result_cannot_overwrite_the_end_reason() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Ended(HostEnd::Expired));
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Picked {
            ticket,
            result: Err("Screen capture did not start".to_owned()),
        });
        view.on(HostEvent::ShareFailed("Sharing failed".to_owned()));
        assert!(matches!(
            &view.phase,
            HostPhase::Ended {
                end: HostEnd::Expired,
                opened: true
            }
        ));
        assert_eq!(view.notice, None);
    }

    #[test]
    fn ending_drops_requests_reconnecting_and_viewers() {
        let mut view = open_view();
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::Reconnecting(true));
        view.viewers.insert("v1".to_owned(), ViewerCard::default());
        view.on(HostEvent::Ended(HostEnd::Closed));
        assert!(view.open().is_none());
        assert!(view.viewers.is_empty());
        assert!(view.countdown.is_none());
        assert!(!view.can_chat());
    }

    #[test]
    fn join_requests_are_deduplicated_and_removed_when_gone() {
        let mut view = open_view();
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::JoinRequested(request("p2")));
        assert_eq!(view.open().map(|o| o.requests.len()), Some(2));
        view.on(HostEvent::RequestGone("p1".to_owned()));
        let open = view.open().expect("open");
        assert_eq!(open.requests.len(), 1);
        assert_eq!(open.requests[0].peer_id, "p2");
    }

    #[test]
    fn pause_resume_and_stop_follow_the_session() {
        let mut view = open_view();
        assert_eq!(view.on(HostEvent::Pause), HostEffect::None);
        assert_eq!(view.on(HostEvent::Resume), HostEffect::None);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.on(HostEvent::Pause), HostEffect::PauseShare);
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(view.on(HostEvent::Share), HostEffect::None);
        assert_eq!(view.on(HostEvent::Resume), HostEffect::ResumeShare);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::StopShare);
    }

    #[test]
    fn each_pick_gets_a_fresh_ticket() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::CancelPick);
        let second = pick(&mut view);
        assert_ne!(first, second);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket: first,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        assert_eq!(view.picking_ticket(), Some(second));
    }

    #[test]
    fn close_unconfirmed_reads_truthfully() {
        let end = HostEnd::CloseUnconfirmed;
        assert_eq!(end.headline(true), "The room may still be open");
        assert!(end.detail().contains("may stay open"));
        assert_eq!(
            HostEnd::Failed("x".to_owned()).headline(false),
            "Couldn't open the room"
        );
    }
}

/// A room accepts one decoded-frame receipt, then remains Confirmed until dropped.
#[derive(PartialEq, Eq)]
pub enum Receipt {
    Waiting,
    Confirmed,
}
impl Receipt {
    pub fn confirm(&mut self) -> bool {
        std::mem::replace(self, Self::Confirmed) == Self::Waiting
    }
}

/// Off rejects points. Enabled accepts one marker. Consecutive points from
/// the same name within 300 ms extend a bounded stroke. Gaps and name changes
/// replace it. Expiry is derived from the most recent timestamp.
pub enum Pointer {
    Off,
    Enabled,
    Visible {
        at: std::time::Instant,
        trail: std::collections::VecDeque<(u16, u16)>,
        name: String,
        x: u16,
        y: u16,
    },
}
impl Pointer {
    pub fn clear(&mut self) {
        if matches!(self, Self::Visible { .. }) {
            *self = Self::Enabled;
        }
    }
    pub fn toggle(&mut self) {
        *self = if matches!(self, Self::Off) {
            Self::Enabled
        } else {
            Self::Off
        };
    }
    pub fn point(&mut self, now: std::time::Instant, name: String, x: u16, y: u16) -> bool {
        let trail = match self {
            Self::Off => return false,
            Self::Visible { at, .. } if now.duration_since(*at).as_millis() < 60 => return false,
            Self::Visible {
                at,
                name: old,
                trail,
                x,
                y,
            } if *old == name && now.duration_since(*at).as_millis() < 300 => {
                if trail.len() >= 31 {
                    trail.pop_front();
                }
                trail.push_back((*x, *y));
                std::mem::take(trail)
            }
            _ => Default::default(),
        };
        *self = Self::Visible {
            at: now,
            name,
            x,
            y,
            trail,
        };
        true
    }
}

#[test]
fn disabled_points_are_dropped_and_receipts_are_once_per_room() {
    let mut pointer = Pointer::Enabled;
    let now = std::time::Instant::now();
    assert!(pointer.point(now, "Sam".into(), 1, 2));
    assert!(!pointer.point(now, "Kim".into(), 1, 2));
    assert!(pointer.point(now + std::time::Duration::from_secs(1), "Kim".into(), 1, 2));
    pointer.clear();
    assert!(matches!(pointer, Pointer::Enabled));
    pointer.toggle();
    pointer.clear();
    assert!(!pointer.point(now, "Kim".into(), 1, 2));
    pointer.toggle();
    assert!(matches!(pointer, Pointer::Enabled));
    let mut receipt = Receipt::Waiting;
    assert!(receipt.confirm());
    assert!(!receipt.confirm());
}

#[test]
fn pointer_strokes_are_bounded_and_do_not_cross_names_or_pauses() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut p = Pointer::Enabled;
    for i in 0..40 {
        assert!(p.point(
            start + Duration::from_millis(i * 80),
            "A".into(),
            i as u16,
            1
        ));
    }
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.len()==31));
    assert!(p.point(start + Duration::from_millis(3200), "B".into(), 0, 1));
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.is_empty()));
    assert!(p.point(start + Duration::from_millis(3600), "B".into(), 0, 1));
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.is_empty()));
}
