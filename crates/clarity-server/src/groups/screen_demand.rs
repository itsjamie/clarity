//! The screen catalog is scoped to one admitted voice room. Nothing is
//! persisted, and a new seat always has a new publisher/viewer identity.
pub(super) mod legacy;
#[cfg(test)]
mod tests;

use clarity_protocol::{
    CallScreen, SCREEN_WATCH_LIMIT, ScreenEvent, ScreenOffer, ScreenRequest, ScreenUpload,
};
pub(super) use legacy::LegacyEvent;
use std::collections::BTreeMap;
use uuid::Uuid;

/// Join fixes the control protocol for the lifetime of a seat. Current
/// members may publish one screen and select up to four other offers.
/// A request above the limit leaves the existing selection intact.
/// Legacy members can select only advertised LiveKit video SIDs. Leave is
/// terminal, revoking both offers and selections. Pause retains selections,
/// while a change of share ID retires them, even if that ID is reused.
enum Member {
    Legacy(legacy::Screens),
    Current {
        screen: CallScreen,
        watching: Vec<String>,
    },
}

#[derive(Default)]
pub(super) struct Demand(BTreeMap<String, Member>);

impl Demand {
    pub(super) fn join(&mut self, id: &str, current: bool) {
        let member = if current {
            Member::Current {
                screen: CallScreen::Off,
                watching: Vec::new(),
            }
        } else {
            Member::Legacy(legacy::Screens::default())
        };
        self.0.entry(id.into()).or_insert(member);
    }

    pub(super) fn leave(&mut self, id: &str) {
        if let Some(Member::Current { screen, .. }) = self.0.remove(id) {
            self.retire(id, &screen);
        }
    }

    fn retire(&mut self, publisher: &str, screen: &CallScreen) {
        if let Some(id) = screen.id() {
            let key = format!("{publisher}/{id}");
            for member in self.0.values_mut() {
                match member {
                    Member::Current { watching, .. } => {
                        watching.retain(|selected| selected != &key)
                    }
                    Member::Legacy(screens) => screens.retire(publisher),
                }
            }
        }
    }

    pub(super) fn legacy(&mut self, id: &str, event: &LegacyEvent) -> bool {
        if let Some(Member::Legacy(screens)) = self.0.get_mut(id) {
            screens.apply(event)
        } else {
            false
        }
    }

    pub(super) fn apply(&mut self, id: &str, request: ScreenRequest) -> bool {
        match request {
            ScreenRequest::Hello { .. } => false,
            ScreenRequest::Publish { screen: next } => {
                let Some(Member::Current { screen, .. }) = self.0.get_mut(id) else {
                    return false;
                };
                if *screen == next || next.id().is_some_and(|v| Uuid::try_parse(v).is_err()) {
                    return false;
                }
                let before = std::mem::replace(screen, next);
                if before.id() != screen.id() {
                    self.retire(id, &before);
                }
                true
            }
            ScreenRequest::Select { mut ids } => {
                if ids.len() > SCREEN_WATCH_LIMIT {
                    return false;
                }
                // Filter stale members independently so a race with a withdrawal
                // cannot strand a Stop for another selection.
                ids.retain(|key| {
                    let Some((publisher, share)) = key.split_once('/') else {
                        return false;
                    };
                    publisher != id
                        && matches!(self.0.get(publisher),
                        Some(Member::Current { screen, .. }) if screen.id() == Some(share))
                });
                // Display order belongs to the viewer. Demand is a set.
                ids.sort_unstable();
                ids.dedup();
                let Some(Member::Current { watching, .. }) = self.0.get_mut(id) else {
                    return false;
                };
                if *watching == ids {
                    return false;
                }
                *watching = ids;
                true
            }
        }
    }

    pub(super) fn update(&self, id: &str) -> Option<ScreenEvent> {
        let Member::Current { screen, .. } = self.0.get(id)? else {
            return None;
        };
        let screens = self
            .0
            .iter()
            .filter_map(|(publisher, member)| {
                let Member::Current { screen, .. } = member else {
                    return None;
                };
                (publisher != id && screen.id().is_some()).then(|| ScreenOffer {
                    publisher: publisher.clone(),
                    screen: screen.clone(),
                })
            })
            .collect();
        Some(ScreenEvent::Update {
            screens,
            upload: self.upload(id, screen),
        })
    }

    fn upload(&self, publisher: &str, screen: &CallScreen) -> ScreenUpload {
        let Some(id) = screen.id() else {
            return ScreenUpload::Off;
        };
        let key = format!("{publisher}/{id}");
        let paused = matches!(screen, CallScreen::Paused { .. });
        let watching = self.0.values().any(|member| match member {
            Member::Legacy(screens) => screens.watching(publisher, &key),
            Member::Current { watching, .. } => watching.contains(&key),
        });
        if !paused && watching {
            ScreenUpload::Sending { id: id.into() }
        } else if watching || self.0.values().any(|v| matches!(v, Member::Legacy(_))) {
            ScreenUpload::Announced {
                id: id.into(),
                paused,
            }
        } else {
            ScreenUpload::Off
        }
    }
}
