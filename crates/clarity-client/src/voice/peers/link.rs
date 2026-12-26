//! A failed peer replaces its own negotiation. It cannot take down the call,
//! change the route of any other peer, or choose a forwarding server.
use super::*;
use clarity_media::PeerTransport;
use clarity_protocol::{PeerLink, PeerSource};

/// Starting waits for a connected transport, Active carries media. Failure,
/// timeout or disconnection starts a grace period. Only a transient disconnect
/// can reconnect during that window. Replacing is terminal for this link ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase<T> {
    Starting(T, Instant),
    Active(T),
    Disconnected(T, Instant),
    Failed(Instant),
    Replacing,
}

impl<T> Phase<T> {
    fn live(&self) -> Option<&T> {
        match self {
            Self::Starting(job, _) | Self::Active(job) | Self::Disconnected(job, _) => Some(job),
            Self::Failed(_) | Self::Replacing => None,
        }
    }

    fn connected(&mut self) {
        *self = match std::mem::replace(self, Self::Replacing) {
            Self::Starting(job, _) | Self::Disconnected(job, _) => Self::Active(job),
            prior => prior,
        };
    }

    fn disconnected(&mut self, now: Instant) {
        *self = match std::mem::replace(self, Self::Replacing) {
            Self::Starting(job, _) | Self::Active(job) => {
                Self::Disconnected(job, now + Duration::from_secs(4))
            }
            prior => prior,
        };
    }

    fn failed(&mut self, now: Instant) {
        if self.live().is_some() {
            *self = Self::Failed(now + Duration::from_secs(3));
        }
    }

    fn retry(&mut self, now: Instant) -> bool {
        match self {
            Self::Starting(_, t) | Self::Disconnected(_, t) | Self::Failed(t) if now >= *t => {
                *self = Self::Replacing;
                true
            }
            _ => false,
        }
    }
}

pub(super) struct Link {
    pub publisher: String,
    pub source: PeerSource,
    state: Phase<Job>,
}

struct Job {
    transport: Arc<PeerTransport>,
    task: JoinHandle<()>,
    signals: mpsc::Sender<PeerSignal>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
        self.transport.playback(true, 0.0, None);
    }
}

impl Link {
    pub fn start(call: &PeerCall, receiver: &VoiceReceiver, id: &str, link: &PeerLink) -> Self {
        let sending = call.identity == link.publisher;
        let opened = if sending {
            call.outputs.as_ref().and_then(|outputs| {
                PeerTransport::send(outputs, &call.ice, &link.source, call.test).ok()
            })
        } else {
            PeerTransport::listen(
                receiver,
                &call.ice,
                &link.publisher,
                &link.source,
                call.test,
            )
            .ok()
        };
        let mut result = Self {
            publisher: link.publisher.clone(),
            source: link.source.clone(),
            state: Phase::Failed(Instant::now() + Duration::from_secs(3)),
        };
        if let Some((transport, mut rx)) = opened {
            let transport = Arc::new(transport);
            let (signals, mut input) = mpsc::channel(96);
            let (media, id, send) = (transport.clone(), id.to_owned(), call.tx.clone());
            let task = tokio::spawn(async move {
                let signal = |signal| {
                    let _ = send.send(Update::Signal(id.clone(), signal));
                };
                let event = |event| {
                    let _ = send.send(Update::Media(id.clone(), event));
                };
                // Both sides have exactly one description. Queue ICE until the
                // remote SDP is applied. No negotiation can block call controls.
                let descriptions = async {
                    if sending {
                        signal(PeerSignal::Offer {
                            sdp: media.offer().await?,
                        });
                    }
                    let sdp = loop {
                        match input.recv().await {
                            Some(PeerSignal::Offer { sdp }) if !sending => break sdp,
                            Some(PeerSignal::Answer { sdp }) if sending => break sdp,
                            Some(PeerSignal::Candidate { line, value }) => {
                                media.candidate(line, value)
                            }
                            Some(_) => {}
                            None => return Ok::<(), String>(()),
                        }
                    };
                    if let Some(sdp) = media.describe(&sdp).await? {
                        signal(PeerSignal::Answer { sdp });
                    }
                    Ok(())
                };
                if !matches!(timeout(WAIT, descriptions).await, Ok(Ok(()))) {
                    event(VoiceRxEvent::Failed);
                    return;
                }
                loop {
                    tokio::select! {
                        incoming = input.recv() => match incoming {
                            Some(PeerSignal::Candidate { line, value }) => media.candidate(line, value),
                            Some(_) => {}
                            None => return,
                        },
                        next = rx.recv() => match next {
                            Some(VoiceRxEvent::Candidate { line, value }) => signal(PeerSignal::Candidate { line, value }),
                            Some(next) => event(next),
                            None => { event(VoiceRxEvent::Failed); return; }
                        }
                    }
                }
            });
            result.state = Phase::Starting(
                Job {
                    transport,
                    task,
                    signals,
                },
                Instant::now() + WAIT,
            );
        }
        result
    }

    pub fn receive(&mut self, signal: PeerSignal) {
        if let Some(job) = self.state.live()
            && job.signals.try_send(signal).is_err()
        {
            self.state.failed(Instant::now());
        }
    }

    pub fn transport(&self) -> Option<&PeerTransport> {
        self.state.live().map(|job| job.transport.as_ref())
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        self.state.retry(now)
    }

    pub fn event(&mut self, event: VoiceRxEvent, peer: Option<&VoicePeer>) -> Option<VoiceEvent> {
        self.state.live()?;
        match event {
            VoiceRxEvent::Connected => self.state.connected(),
            VoiceRxEvent::TransportLost => self.state.disconnected(Instant::now()),
            VoiceRxEvent::Failed => self.state.failed(Instant::now()),
            VoiceRxEvent::Speech { at, .. } if self.source == PeerSource::Microphone => {
                return Some(VoiceEvent::Speech {
                    at,
                    peer: peer?.clone(),
                });
            }
            VoiceRxEvent::Audio { at, .. } if self.source == PeerSource::Microphone => {
                return Some(VoiceEvent::Audio {
                    at,
                    peer: peer?.clone(),
                });
            }
            VoiceRxEvent::Audio { .. }
                if matches!(self.source, PeerSource::Screen { sound: true, .. }) =>
            {
                return Some(VoiceEvent::ScreenSound);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovered_peer_cancels_its_retry_and_a_retired_id_stays_retired() {
        let now = Instant::now();
        let mut starting = Phase::Starting(1, now + WAIT);
        assert!(!starting.retry(now));
        let mut gap = starting;
        gap.disconnected(now);
        let mut live = starting;
        live.connected();
        assert_eq!(live.live(), Some(&1));
        assert!(!live.retry(now + WAIT));
        live.disconnected(now);
        assert_eq!(gap, live);
        gap.disconnected(now + WAIT);
        assert_eq!(gap, live);
        live.connected();
        assert!(!live.retry(now + WAIT));
        live.failed(now);
        assert!(live.live().is_none());
        assert!(!live.retry(now));
        live.connected();
        assert!(live.retry(now + Duration::from_secs(3)));
        assert!(gap.retry(now + Duration::from_secs(4)));
        assert!(starting.retry(now + WAIT));
        for mut retired in [starting, gap, live] {
            retired.connected();
            retired.disconnected(now);
            retired.failed(now);
            assert!(!retired.retry(now + WAIT));
            assert_eq!(retired, Phase::Replacing);
        }
    }
}
