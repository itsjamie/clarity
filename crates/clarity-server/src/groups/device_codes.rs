//! Codes that let one more device into an account, such as `K7QM4-RTX9P`.
//! They exist only in the memory of the worker that owns the database, so a
//! code never races a removal or a recovery. A restart forgets them all, which
//! costs one more click.
use super::store::Store;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clarity_protocol::{DeviceLink, GroupCommand, GroupError, GroupReply, links};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const SECONDS: u32 = 600;

type Key = [u8; 32];

/// The device that signed a command, and the account it acts for if that is
/// not its own.
pub(super) struct Signer {
    pub key: Key,
    pub acting_for: Option<String>,
}

impl Signer {
    /// The public key of the account.
    pub fn account(&self) -> String {
        self.acting_for
            .clone()
            .unwrap_or_else(|| STANDARD.encode(self.key))
    }
}

/// The codes for devices, at most one for each account. A code goes through
/// these states:
///
/// - `Open`: nobody used it. It works for any device.
/// - `Used`: one device got in with it. It works for that device alone, which
///   sends it again if the answer was lost.
/// - Gone: it ran out or left the list. This is the end, and nobody can tell
///   it from a code that never was.
///
/// The events:
///
/// - `issue` adds an `Open` code. The last code of the same account is gone.
/// - `find` and `shown` change nothing. The first says if a code works for a
///   device, the second what became of the code of an account.
/// - `used`, after the database let the device in: `Open` becomes `Used`. If
///   the database refused, the code stays as it was, so that somebody can make
///   room for the device and try again.
/// - `withdraw`, after every change of members and devices: a code is gone if
///   its issuer may not link devices now, or if the device that used it was
///   removed. It stays gone when they get their access back.
/// - Ten minutes after `issue` the code is gone.
///
/// There is no limit for the server, because one person could use it up for
/// everybody. The limits of groups and direct messages are enough, because an
/// issuer has to be in one of them. The list holds only digests, and a code is
/// found by its digest.
#[derive(Default)]
pub(super) struct DeviceCodes(HashMap<String, DeviceCode>);

struct DeviceCode {
    /// Tells the codes of an account apart without saying what they are.
    id: String,
    digest: Key,
    issuer: Signer,
    until: Instant,
    state: State,
}

enum State {
    Open,
    Used(Key),
}

impl DeviceCodes {
    fn issue(&mut self, issuer: Signer, id: String, code: &str, now: Instant) {
        self.0.retain(|_, code| now < code.until);
        let account = issuer.account();
        let code = DeviceCode {
            id,
            digest: Sha256::digest(code).into(),
            issuer,
            until: now + Duration::from_secs(SECONDS.into()),
            state: State::Open,
        };
        self.0.insert(account, code);
    }

    /// The code as somebody typed it, if it works for this device.
    fn find(&mut self, typed: &str, device: &Key, now: Instant) -> Option<&mut DeviceCode> {
        let digest: Key = Sha256::digest(links::device_code(typed)?).into();
        self.0
            .values_mut()
            .find(|code| code.digest == digest && now < code.until && code.works_for(device))
    }

    /// The code of an account as its own device may see it, if it works.
    pub fn shown(&self, account: &str, now: Instant) -> Option<DeviceLink> {
        let code = self.0.get(account).filter(|code| now < code.until)?;
        Some(DeviceLink {
            id: code.id.clone(),
            used_by: match &code.state {
                State::Open => None,
                State::Used(device) => Some(STANDARD.encode(device)),
            },
        })
    }

    /// `lost` says if an issuer, or the device that used its code, has no
    /// access any more.
    fn withdraw(&mut self, lost: impl Fn(&Signer, Option<&Key>) -> bool) {
        self.0.retain(|_, code| match &code.state {
            State::Open => !lost(&code.issuer, None),
            State::Used(device) => !lost(&code.issuer, Some(device)),
        });
    }
}

impl DeviceCode {
    fn works_for(&self, device: &Key) -> bool {
        match &self.state {
            State::Open => true,
            State::Used(first) => first == device,
        }
    }

    fn used(&mut self, device: Key) {
        self.state = State::Used(device);
    }
}

/// The effects: everything that asks the database.
impl DeviceCodes {
    /// Runs `IssueDeviceLink` and `RedeemDeviceLink`.
    pub fn execute(
        &mut self,
        store: &mut Store,
        signer: Signer,
        command: GroupCommand,
        now: Instant,
    ) -> Result<GroupReply, GroupError> {
        match command {
            GroupCommand::IssueDeviceLink => {
                store.check_link(&signer, None)?;
                let id = uuid::Uuid::new_v4().to_string();
                let code = clarity_core::new_device_code();
                self.issue(signer, id.clone(), &code, now);
                Ok(GroupReply::DeviceLinkIssued {
                    id,
                    code,
                    seconds: SECONDS,
                })
            }
            // Only a device itself can ask to be let in.
            GroupCommand::RedeemDeviceLink { code, name } if signer.acting_for.is_none() => {
                let code = self
                    .find(&code, &signer.key, now)
                    .ok_or(GroupError::InvalidInvite)?;
                let name = name.unwrap_or_default();
                let reply = store.link_by_code(&code.issuer, &signer.key, &name)?;
                code.used(signer.key);
                Ok(reply)
            }
            _ => Err(GroupError::Forbidden),
        }
    }

    /// Call this after every change of members and devices. A failure to read
    /// the database ends the codes too.
    pub fn revalidate(&mut self, store: &Store) {
        self.withdraw(|issuer, device| store.check_link(issuer, device).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "K7QM4RTX9P";
    const OTHER: &str = "23456789AB";

    fn signer(n: u8) -> Signer {
        Signer {
            key: [n; 32],
            acting_for: None,
        }
    }

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    impl DeviceCodes {
        /// Gives the code itself as its ID, which only a test may do.
        fn make(&mut self, issuer: Signer, code: &str, now: Instant) {
            self.issue(issuer, code.into(), code, now);
        }

        fn works(&mut self, code: &str, n: u8, now: Instant) -> bool {
            self.find(code, &[n; 32], now).is_some()
        }

        fn use_code(&mut self, code: &str, n: u8, now: Instant) {
            self.find(code, &[n; 32], now).unwrap().used([n; 32]);
        }
    }

    #[test]
    fn an_open_code_works_for_any_device_until_one_was_let_in() {
        let now = Instant::now();
        let mut codes = DeviceCodes::default();
        assert!(!codes.works(CODE, 2, now));
        codes.make(signer(1), CODE, now);
        // Asking is not using. The database may still say no.
        for _ in 0..2 {
            assert!(codes.works(CODE, 2, now) && codes.works(CODE, 3, now));
        }
        assert!(!codes.works(OTHER, 2, now));
        codes.use_code(CODE, 2, now);
        // The answer may have been lost, so the same device can ask again.
        codes.use_code(CODE, 2, now);
        assert!(codes.works(CODE, 2, now));
        assert!(!codes.works(CODE, 3, now) && !codes.works(CODE, 1, now));
    }

    #[test]
    fn a_code_ends_after_ten_minutes_used_or_not() {
        let start = Instant::now();
        let mut codes = DeviceCodes::default();
        codes.make(signer(1), CODE, start);
        codes.make(signer(2), OTHER, start);
        codes.use_code(OTHER, 3, at(start, 599_999));
        assert!(codes.works(CODE, 3, at(start, 599_999)));
        for (code, device) in [(CODE, 3), (OTHER, 3), (OTHER, 4)] {
            assert!(!codes.works(code, device, at(start, 600_000)));
        }
    }

    #[test]
    fn a_new_code_ends_only_the_last_one_of_the_same_account() {
        let now = Instant::now();
        let mut codes = DeviceCodes::default();
        for used in [false, true] {
            codes.make(signer(1), CODE, now);
            codes.make(signer(2), OTHER, now);
            if used {
                codes.use_code(CODE, 3, now);
            }
            codes.make(signer(1), "CDEFGHJKMN", now);
            assert!(!codes.works(CODE, 3, now));
            assert!(codes.works("CDEFGHJKMN", 3, now) && codes.works(OTHER, 3, now));
        }
        // A device that stands in for the account asks for the same account.
        let replacement = Signer {
            key: [4; 32],
            acting_for: Some(signer(1).account()),
        };
        codes.make(replacement, CODE, now);
        assert!(!codes.works("CDEFGHJKMN", 3, now));
        assert_eq!(codes.0.len(), 2);
    }

    #[test]
    fn a_code_is_gone_for_good_once_its_issuer_or_its_device_lost_access() {
        let now = Instant::now();
        // 3 used the code of 1. Nobody used the one of 2.
        for (n, used, open) in [
            (1, false, true),
            (3, false, true),
            (2, true, false),
            (4, true, true),
        ] {
            let mut codes = DeviceCodes::default();
            codes.make(signer(1), CODE, now);
            codes.make(signer(2), OTHER, now);
            codes.use_code(CODE, 3, now);
            let lost = [n; 32];
            codes.withdraw(|issuer, device| issuer.key == lost || device == Some(&lost));
            codes.withdraw(|_, _| false);
            assert_eq!(codes.works(CODE, 3, now), used, "{n} lost access");
            assert_eq!(codes.works(OTHER, 3, now), open, "{n} lost access");
        }
    }

    #[test]
    fn nobody_can_use_up_the_codes_of_others() {
        let start = Instant::now();
        let mut codes = DeviceCodes::default();
        for n in 0..5000_u32 {
            let mut key = [0; 32];
            key[..4].copy_from_slice(&n.to_be_bytes());
            let acting_for = None;
            codes.make(Signer { key, acting_for }, OTHER, start);
        }
        let late = at(start, 599_999);
        codes.make(signer(1), CODE, late);
        assert_eq!(codes.0.len(), 5001);
        assert!(codes.works(CODE, 2, late));
        // Those that ran out do not stay in memory.
        codes.make(signer(2), OTHER, at(start, 600_000));
        assert_eq!(codes.0.len(), 2);
        assert!(codes.works(CODE, 2, at(start, 600_000)));
    }

    #[test]
    fn an_account_sees_what_became_of_its_last_code_as_long_as_that_works() {
        let start = Instant::now();
        let mut codes = DeviceCodes::default();
        let link = |id: &str, used_by: Option<u8>| {
            Some(DeviceLink {
                id: id.into(),
                used_by: used_by.map(|n| signer(n).account()),
            })
        };
        let [own, other] = [1, 2].map(|n| signer(n).account());
        assert_eq!(codes.shown(&own, start), None);
        codes.make(signer(1), CODE, start);
        assert_eq!(codes.shown(&own, start), link(CODE, None));
        assert_eq!(codes.shown(&other, start), None);
        codes.use_code(CODE, 3, start);
        assert_eq!(codes.shown(&own, start), link(CODE, Some(3)));
        // The same device comes in with the next one.
        codes.make(signer(1), OTHER, start);
        assert_eq!(codes.shown(&own, start), link(OTHER, None));
        codes.use_code(OTHER, 3, start);
        assert_eq!(codes.shown(&own, start), link(OTHER, Some(3)));
        assert_eq!(codes.shown(&own, at(start, 599_999)), link(OTHER, Some(3)));
        assert_eq!(codes.shown(&own, at(start, 600_000)), None);
        codes.withdraw(|_, _| true);
        assert_eq!(codes.shown(&own, start), None);
    }

    #[test]
    fn a_code_is_read_as_people_type_it() {
        let now = Instant::now();
        let mut codes = DeviceCodes::default();
        codes.make(signer(1), CODE, now);
        for typed in [CODE, "K7QM4-RTX9P", " k7qm4 rtx9p\n"] {
            assert!(codes.works(typed, 2, now), "{typed:?}");
        }
        for typed in ["", "K7QM4RTX9", "K7QM4RTX9PP", "K7QM4RTX90", "clr-AAAA"] {
            assert!(!codes.works(typed, 2, now), "{typed:?}");
        }
    }
}
