use clarity_protocol::IceConfiguration;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

/// `CLARITY_LOCAL_MEDIA=1` keeps every media connection of a debug build on
/// 127.0.0.1. Local tests and a local call server need nothing else, and
/// Windows has no firewall question to ask about each new test program.
/// Release builds ignore it.
pub(crate) fn local_only() -> bool {
    cfg!(debug_assertions) && std::env::var_os("CLARITY_LOCAL_MEDIA").is_some()
}

/// libnice normally excludes loopback. The synthetic voice lab and
/// local media unit tests must work without an external interface.
pub(crate) fn loopback_only(peer: &gstreamer::Element) -> Result<(), String> {
    use gstreamer::{glib, prelude::*};
    // Standalone media tests may reach libnice before any signaling
    // socket has initialized Winsock.
    #[cfg(windows)]
    let _socket =
        std::net::UdpSocket::bind("127.0.0.1:0").map_err(|_| "Cannot bind voice loopback")?;
    let agent = peer.property::<glib::Object>("ice-agent");
    if glib::subclass::SignalId::lookup("add-local-ip-address", agent.type_()).is_some()
        && agent.emit_by_name::<bool>("add-local-ip-address", &[&"127.0.0.1"])
    {
        Ok(())
    } else {
        Err("Media tests require loopback ICE support".into())
    }
}

/// ICE server endpoints in the `scheme://user:pass@host` form the media stack
/// consumes, translated from the `scheme:host` form used on the wire (RFC 7064
/// and RFC 7065, where credentials travel out of band).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct IceEndpoints {
    pub stun_server: Option<String>,
    pub turn_servers: Vec<String>,
}

impl IceEndpoints {
    /// Unit tests without a relay stay on this computer, and so does
    /// everything after `CLARITY_LOCAL_MEDIA`.
    pub(crate) fn bind_local(&self, peer: &gstreamer::Element) -> Result<(), String> {
        let fixture = cfg!(test) && self.stun_server.is_none() && self.turn_servers.is_empty();
        if fixture || local_only() {
            loopback_only(peer)?;
        }
        Ok(())
    }
}

/// Ready reuses the installed credentials. A restart with new endpoints
/// consumes one of four updates because GStreamer retains every added URI.
/// A failed install (including a partial initial set) or a fifth change
/// requires a new transport on the next restart (terminal).
/// Healthy media does not renegotiate when credentials rotate.
pub(crate) enum RelayRotation {
    Ready {
        current: IceEndpoints,
        remaining: u8,
    },
    Rebuild,
}

impl RelayRotation {
    fn new(current: IceEndpoints) -> Self {
        Self::Ready {
            current,
            remaining: 4,
        }
    }

    /// Try all alternatives even after a refusal. Direct media or one
    /// accepted relay can still work until recovery is actually requested.
    pub(crate) fn install(current: IceEndpoints, mut add: impl FnMut(&String) -> bool) -> Self {
        let mut complete = true;
        for turn in &current.turn_servers {
            if !add(turn) {
                tracing::warn!("a TURN server from the room configuration was not accepted");
                complete = false;
            }
        }
        if complete {
            Self::new(current)
        } else {
            Self::Rebuild
        }
    }

    /// Reserve before installation. Failed partial writes are terminal.
    fn reserve(&mut self, endpoints: &IceEndpoints) -> Result<bool, ()> {
        let Self::Ready { current, remaining } = self else {
            return Err(());
        };
        if current == endpoints {
            return Ok(false);
        }
        if *remaining == 0 {
            *self = Self::Rebuild;
            return Err(());
        }
        *remaining -= 1;
        current.clone_from(endpoints);
        Ok(true)
    }

    fn rejected(&mut self) {
        *self = Self::Rebuild;
    }

    pub(crate) fn apply(&mut self, endpoints: &IceEndpoints, webrtc: &gstreamer::Element) -> bool {
        use gstreamer::prelude::*;
        match self.reserve(endpoints) {
            Ok(false) => true,
            Err(()) => false,
            Ok(true) => {
                if let Some(stun) = &endpoints.stun_server {
                    webrtc.set_property("stun-server", stun);
                }
                if endpoints
                    .turn_servers
                    .iter()
                    .all(|turn| webrtc.emit_by_name::<bool>("add-turn-server", &[turn]))
                {
                    true
                } else {
                    self.rejected();
                    false
                }
            }
        }
    }
}
pub(crate) fn ice_endpoints(configuration: &IceConfiguration) -> IceEndpoints {
    let mut stun_server = None;
    let mut turn_servers = Vec::new();
    for server in &configuration.ice_servers {
        for url in &server.urls {
            if let Some(rest) = url.strip_prefix("stun:") {
                if stun_server.is_none() {
                    stun_server = Some(format!("stun://{rest}"));
                }
                continue;
            }
            let Some((scheme @ ("turn" | "turns"), rest)) = url.split_once(':') else {
                continue;
            };
            let credentials = match (&server.username, &server.credential) {
                (Some(username), Some(credential)) => {
                    format!("{}:{}@", encode(username), encode(credential))
                }
                _ => String::new(),
            };
            turn_servers.push(format!("{scheme}://{credentials}{rest}"));
        }
    }
    IceEndpoints {
        stun_server,
        turn_servers,
    }
}

fn encode(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

#[cfg(test)]
mod tests {
    use clarity_protocol::IceServer;

    use super::*;

    fn configuration(servers: Vec<IceServer>) -> IceConfiguration {
        IceConfiguration {
            expires_at: "2026-01-01T00:00:00Z".into(),
            ice_servers: servers,
        }
    }

    #[test]
    fn partial_initial_install_tries_other_relays_and_requires_rebuild_on_restart() {
        let endpoints = IceEndpoints {
            stun_server: None,
            turn_servers: vec!["first".into(), "second".into(), "last".into()],
        };
        let mut attempted = Vec::new();
        let mut rotation = RelayRotation::install(endpoints.clone(), |url| {
            attempted.push(url.clone());
            url != "second"
        });
        assert_eq!(attempted, endpoints.turn_servers);
        assert_eq!(rotation.reserve(&endpoints), Err(()));
        let mut healthy = RelayRotation::install(endpoints.clone(), |_| true);
        assert_eq!(healthy.reserve(&endpoints), Ok(false));
    }

    #[test]
    fn a_partial_install_cannot_be_mistaken_for_a_successful_update() {
        let mut rotation = RelayRotation::new(ice_endpoints(&configuration(vec![])));
        let updated = ice_endpoints(&configuration(vec![IceServer {
            urls: vec!["turn:relay.example.test:3478".into()],
            username: Some("1:viewer".into()),
            credential: Some("test".into()),
        }]));
        assert_eq!(rotation.reserve(&updated), Ok(true));
        rotation.rejected();
        assert_eq!(rotation.reserve(&updated), Err(()));
    }

    #[test]
    fn only_a_restart_with_changed_credentials_consumes_rotation_capacity() {
        let endpoints = |generation: u8| {
            ice_endpoints(&configuration(vec![IceServer {
                urls: vec!["turn:relay.example.test:3478".into()],
                username: Some(format!("{generation}:viewer")),
                credential: Some("test".into()),
            }]))
        };
        let mut rotation = RelayRotation::new(endpoints(0));
        assert_eq!(rotation.reserve(&endpoints(0)), Ok(false));
        for generation in 1..=4 {
            assert_eq!(rotation.reserve(&endpoints(generation)), Ok(true));
            assert_eq!(rotation.reserve(&endpoints(generation)), Ok(false));
        }
        assert_eq!(rotation.reserve(&endpoints(5)), Err(()));
        assert_eq!(rotation.reserve(&endpoints(4)), Err(()));
    }

    #[test]
    fn translates_stun_and_turn_urls() {
        let endpoints = ice_endpoints(&configuration(vec![
            IceServer {
                urls: vec!["stun:stun.example.com:3478".into()],
                username: None,
                credential: None,
            },
            IceServer {
                urls: vec!["turn:relay.example.com:3478?transport=udp".into()],
                username: Some("1700000000:clarity".into()),
                credential: Some("se/cr+et=".into()),
            },
        ]));

        assert_eq!(
            endpoints.stun_server.as_deref(),
            Some("stun://stun.example.com:3478")
        );
        assert_eq!(
            endpoints.turn_servers,
            vec![
                "turn://1700000000%3Aclarity:se%2Fcr%2Bet%3D@relay.example.com:3478?transport=udp"
                    .to_owned()
            ]
        );
    }

    #[test]
    fn ignores_unknown_schemes_and_keeps_first_stun() {
        let endpoints = ice_endpoints(&configuration(vec![IceServer {
            urls: vec![
                "stun:a.example.com".into(),
                "stun:b.example.com".into(),
                "http://not-ice.example.com".into(),
            ],
            username: None,
            credential: None,
        }]));

        assert_eq!(
            endpoints.stun_server.as_deref(),
            Some("stun://a.example.com")
        );
        assert!(endpoints.turn_servers.is_empty());
    }
}
