//! Linked devices: the ones that use these groups, and the sheet with a code
//! for one more. How this device gets to the groups of another one is in
//! `group_linking.rs`.
use super::{
    Groups, Task,
    account::{Standing, loading, loading_rows},
    direct, explanation,
    private::{Access, Content},
    settings::{failure_row, nothing},
};
use crate::{
    icons::{self, Icon},
    state::device_name,
    theme::{Palette, mono},
    ui::{
        Button, Choice, Confirm, CopyButton, SettingsGroup, SettingsRow, Sheet, Size, heard, keyed,
        outcome, qr_card, row, tag, text, waiting, wrapped,
    },
};
use clarity_client::presence::group_public_key;
use clarity_identity::Identity;
use clarity_protocol::{
    DeviceLink, DeviceName, GroupCommand, GroupError, code,
    links::{AppLink, shown_device_code},
    profile, qr,
};
use egui::{Align, FontId, Sense, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, vec2};
use std::time::{Duration, Instant};

/// As many devices as the server lets into one account beside its first one.
const FULL: usize = 8;

/// Nobody tells when a device came in with a code, so the app asks this often
/// as long as one can.
pub(super) const LOOK: Duration = Duration::from_secs(3);

/// For a server from before it knew such codes.
pub(super) const NO_LINKS: &str =
    "This server can't link devices with a code yet. Whoever runs it can update it.";

/// What stays as it is, whichever groups this device uses.
pub(super) const STAYING: &str = "Your friends and your online status stay those of this device.";
pub(super) const SWITCHING: &str = "Switching ends your call and clears what you were typing.";

/// Another device that uses the groups of an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Device {
    /// Its whole public key.
    pub(super) key: String,
    /// What it calls itself. One that was linked before devices had names has
    /// none.
    name: Option<String>,
}

impl Device {
    /// The list as the server sends it.
    pub(super) fn list(keys: Vec<String>, names: Option<Vec<DeviceName>>) -> Vec<Self> {
        let names = names.unwrap_or_default();
        let name = |key: &str| {
            let said = names.iter().find(|name| name.public_key == key)?;
            Some(profile::shareable(&said.name)).filter(|name| !name.is_empty())
        };
        let device = |key: String| Self {
            name: name(&key),
            key,
        };
        keys.into_iter().map(device).collect()
    }

    fn called(&self) -> String {
        self.name.clone().unwrap_or_else(|| friend_code(&self.key))
    }

    /// What to call the one with this key, also when it just left the list.
    pub(super) fn name_of(devices: &[Self], key: &str) -> String {
        let listed = devices.iter().find(|device| device.key == key);
        listed.map_or_else(|| friend_code(key), Self::called)
    }
}

/// The code that this device shows under Friends.
pub(super) fn friend_code(key: &str) -> String {
    group_public_key(key).map_or_else(|| key.to_owned(), |key| code::encode(&key))
}

/// A code that lets one more device in. It is not `Debug`, so that it can't
/// end up in a log.
pub(super) struct Code {
    id: String,
    /// The way people read and type it.
    shown: String,
    link: String,
    /// The link for a camera, unless the address of the server is too long.
    picture: Option<qr::Code>,
    /// When the server was last asked what became of it.
    looked: Instant,
}

impl Code {
    fn new(id: String, code: String, origin: String, now: Instant) -> Self {
        let shown = shown_device_code(&code);
        let link = AppLink::Device { origin, code }.to_string();
        Self {
            id,
            shown,
            picture: qr::encode(link.as_bytes()),
            link,
            looked: now,
        }
    }
}

/// The sheet that links another device to this account.
///
/// ```text
/// Closed   --"Link a device"-->            Showing   its last code, which may still work
/// Closed   --the same without one-->       Asking
/// Asking   --the server makes a code-->    Showing
/// Asking   --refused | no answer-->        Failed
/// Showing  --a device came in with it-->   Linked
/// Showing  --it is over-->                 Ended
/// Failed | Ended  --"Try again" | "New code"-->  Asking
/// Showing  --closed-->                     Closed    and keeps the code
/// any other --closed-->                    Closed
/// Closed   --its code was used or is over-->  Closed  without it
/// any      --the page closes | access is refused-->  Closed  without a code
/// ```
///
/// Closing the sheet does not retire a code, because somebody may be typing it
/// right now. Only the server knows what became of one, and says so with every
/// list of the devices: the one that came in with it, or nothing once it is
/// over. That is so after ten minutes, when the server started again, and when
/// a newer code was made elsewhere. A closed sheet hears it too, so it never
/// shows a dead code again. No terminal state.
pub(super) enum LinkSheet {
    /// With the last code, as long as a device could come in with it.
    Closed(Option<Code>),
    /// The page asks for a code as for everything it needs.
    Asking,
    Failed(GroupError),
    Showing(Code),
    Ended,
    /// What to call the device.
    Linked(String),
}

impl Default for LinkSheet {
    fn default() -> Self {
        Self::Closed(None)
    }
}

impl LinkSheet {
    pub(super) fn open(&mut self) {
        if let Self::Closed(last) = self {
            *self = last.take().map_or(Self::Asking, Self::Showing);
        }
    }

    fn again(&mut self) {
        if matches!(self, Self::Failed(_) | Self::Ended) {
            *self = Self::Asking;
        }
    }

    pub(super) fn issued(&mut self, id: String, code: String, origin: String, now: Instant) {
        if self.asking() {
            *self = Self::Showing(Code::new(id, code, origin, now));
        }
    }

    pub(super) fn refused(&mut self, error: GroupError) {
        if self.asking() {
            *self = Self::Failed(error);
        }
    }

    /// The devices, and what became of the newest code, unless it is over.
    pub(super) fn listed(&mut self, devices: &[Device], link: Option<&DeviceLink>) {
        let Some(code) = self.waiting() else {
            return;
        };
        let link = link.filter(|link| link.id == code.id);
        let used_by = match link.map(|link| &link.used_by) {
            Some(None) => return,
            Some(Some(key)) => Some(key),
            None => None,
        };
        *self = match (&self, used_by) {
            (Self::Closed(_), _) => Self::Closed(None),
            (_, None) => Self::Ended,
            (_, Some(key)) => Self::Linked(Device::name_of(devices, key)),
        };
    }

    pub(super) fn close(&mut self) {
        *self = match std::mem::take(self) {
            Self::Showing(code) => Self::Closed(Some(code)),
            Self::Closed(last) => Self::Closed(last),
            _ => Self::Closed(None),
        };
    }

    pub(super) fn asking(&self) -> bool {
        matches!(self, Self::Asking)
    }

    #[cfg(test)]
    pub(super) fn shows_a_code(&self) -> bool {
        matches!(self, Self::Showing(_))
    }

    /// The code that a device could still come in with, on screen or not.
    fn waiting(&mut self) -> Option<&mut Code> {
        match self {
            Self::Showing(code) | Self::Closed(Some(code)) => Some(code),
            _ => None,
        }
    }

    /// Whether it is time to ask what became of the code, and when it is the
    /// next time. None while no device can come in.
    pub(super) fn look(&mut self, now: Instant) -> Option<(bool, Duration)> {
        let code = self.waiting()?;
        let rest = (code.looked + LOOK).saturating_duration_since(now);
        if !rest.is_zero() {
            return Some((false, rest));
        }
        code.looked = now;
        Some((true, LOOK))
    }
}

/// The section in the settings.
impl Groups {
    pub(super) fn devices(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        identity: &Identity,
        standing: Standing,
    ) {
        let member = direct::has_membership(&self.roster(), &self.me);
        // Without a list of groups nobody knows what the server can do.
        let old = self.loaded() && !self.links;
        match standing {
            Standing::Unknown | Standing::Trouble(_) => return loading(ui, pal, standing),
            Standing::Own { .. } => {}
            Standing::Retired => SettingsGroup::new().show(ui, pal, |ui| {
                let title = "This device can't open its own groups any more";
                let why = "Another device recovered its account. Before you link this one to it, \
                           replace your identity under Profile.";
                let row = SettingsRow::new(title).sub(why).icon(Icon::Warning);
                row.show(ui, pal, |_| {});
            }),
            Standing::Linked(key) | Standing::Recovered(key) | Standing::Removed(key) => {
                self.borrowed(ui, pal, standing, key);
            }
        }
        if standing.manages() && member {
            self.device_list(ui, pal, identity);
        }
        match (standing.manages(), old) {
            (true, true) => SettingsGroup::new().show(ui, pal, |ui| nothing(ui, pal, NO_LINKS)),
            (true, false) => self.add_device(ui, pal, member),
            (false, _) => {}
        }
        if !matches!(standing, Standing::Linked(_) | Standing::Recovered(_)) && !old {
            self.code_field(ui, pal, member);
        }
    }

    /// The groups come from another account than the one of this device.
    fn borrowed(&mut self, ui: &mut Ui, pal: &Palette, standing: Standing, account: [u8; 32]) {
        let (icon, title, only) = match standing {
            Standing::Removed(_) => (Icon::Warning, "The other device removed this one", ""),
            Standing::Recovered(_) => (Icon::Link, "Uses the account you recovered", ""),
            _ => (
                Icon::Link,
                "Uses the groups of another device",
                "Only the other device can link and remove devices. ",
            ),
        };
        let own = SettingsGroup::new()
            .title("This device")
            .note(&format!("{only}{STAYING} {SWITCHING}"))
            .show(ui, pal, |ui| {
                let code = code::encode(&account);
                let row = SettingsRow::new(title).code(&code).icon(icon);
                row.show(ui, pal, |ui| {
                    let own = Button::neutral("Use this device's own groups");
                    own.show(ui, pal).clicked()
                })
            });
        let Content::Devices { leaving, .. } = &mut self.private.content else {
            return;
        };
        let recovered = matches!(standing, Standing::Recovered(_));
        *leaving |= own && recovered;
        let mut leave = own && !recovered;
        if *leaving {
            let sheet = Confirm::new(
                "leave account",
                "Use this device's own groups?",
                "Only a recovery code brings the recovered account back to this device. If you \
                 don't have one, make it first under Account recovery.",
                "Use own groups",
            );
            let choice = sheet.danger().show(ui.ctx(), pal);
            leave |= choice == Some(Choice::Confirm);
            *leaving = choice.is_none();
        }
        if leave {
            self.use_account(None);
        }
    }

    fn device_list(&mut self, ui: &mut Ui, pal: &Palette, identity: &Identity) {
        let listing = self.task(|c| *c == GroupCommand::ListDevices);
        let Content::Devices { access, .. } = &self.private.content else {
            return;
        };
        let (mut remove, mut again) = (None, false);
        SettingsGroup::new()
            .title("Devices with access")
            .show(ui, pal, |ui| {
                let code = identity.friend_code();
                let name = device_name(identity);
                let row = SettingsRow::new(&name).code(&code).icon(Icon::Device);
                row.show(ui, pal, |ui| tag(ui, pal, "This device"));
                match access {
                    Access::Known(devices) => {
                        for device in devices {
                            keyed(ui, ("device", &device.key), |ui| {
                                let (name, code) = (device.called(), friend_code(&device.key));
                                let row = SettingsRow::new(&name).code(&code).icon(Icon::Device);
                                let button = Button::neutral("Remove").about(&name);
                                if row.show(ui, pal, |ui| button.show(ui, pal).clicked()) {
                                    remove = Some(device.key.clone());
                                }
                            });
                        }
                    }
                    // Said below, with a way to try again.
                    _ if matches!(listing, Task::Failed(_)) => {}
                    _ => loading_rows(ui, pal, Standing::Unknown),
                }
                again = failure_row(ui, pal, listing, explanation);
            });
        if again {
            self.retry();
        }
        if let Some(public_key) = remove {
            self.ask_first(GroupCommand::RevokeDevice { public_key });
        }
    }

    /// The way to one more device, or why there is none.
    fn add_device(&mut self, ui: &mut Ui, pal: &Palette, member: bool) {
        let Content::Devices { access, sheet, .. } = &mut self.private.content else {
            return;
        };
        let count = match access {
            Access::Known(devices) => Some(devices.len()),
            _ => None,
        };
        let full = count.is_some_and(|count| count >= FULL);
        let (title, sub) = match (member, full) {
            (false, _) => (
                "Add a phone or another computer",
                "Once you're in a group, you can link your other devices here.",
            ),
            (_, true) => (
                "You can't link more devices",
                "This is as many as you can have. Remove one first.",
            ),
            (_, false) => (
                "Add a phone or another computer",
                "It gets your groups and direct messages.",
            ),
        };
        let row = SettingsRow::new(title).sub(sub).icon(Icon::Link);
        let open = SettingsGroup::new().show(ui, pal, |ui| {
            row.show(ui, pal, |ui| {
                let ready = count.is_some() && !full;
                let button = Button::primary("Link a device").enabled(ready);
                member && button.show(ui, pal).clicked()
            })
        });
        if open {
            sheet.open();
            self.requests.forget();
        }
        match sheet.show(ui.ctx(), pal) {
            Some(Act::Again) => sheet.again(),
            Some(Act::Close) => sheet.close(),
            None => {}
        }
    }
}

/// What the user does with the sheet.
enum Act {
    Again,
    Close,
}

impl LinkSheet {
    fn show(&self, ctx: &egui::Context, pal: &Palette) -> Option<Act> {
        if matches!(self, Self::Closed(_)) {
            return None;
        }
        let sheet = Sheet::new("link a device", "Link a device").close_icon();
        let out = sheet.show(ctx, pal, |ui| self.content(ui, pal));
        match out.dismissed {
            true => Some(Act::Close),
            false => out.inner,
        }
    }

    /// It keeps its size while a code comes and goes, and shows all of it in
    /// the smallest window.
    fn content(&self, ui: &mut Ui, pal: &Palette) -> Option<Act> {
        ui.spacing_mut().item_spacing.y = 12.0;
        let act = ui.vertical_centered(|ui| self.card(ui, pal)).inner;
        if matches!(self, Self::Linked(_)) {
            let done = Button::primary("Done").size(Size::Large).full_width();
            return done.show(ui, pal).clicked().then_some(Act::Close);
        }
        let code = match self {
            Self::Showing(code) => Some(code),
            _ => None,
        };
        code_row(ui, pal, code);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for (icon, sentence) in [
                (Icon::Phone, "On a phone, scan this with the camera."),
                (
                    Icon::Monitor,
                    "On a computer, open Clarity Share there, go to Settings, Linked devices, and \
                     enter the code.",
                ),
                (Icon::Clock, "It works once, for 10 minutes."),
            ] {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    icons::show(ui, icon, 18.0, pal.text_muted);
                    wrapped(ui, text(sentence, 14.0, pal.text));
                });
            }
        });
        let means = "That device can read your direct messages and do everything you can in your \
                     groups. You can remove it here at any time.";
        wrapped(ui, text(means, 13.0, pal.text_muted));
        act
    }

    /// The code for a camera, or what is there instead of it.
    fn card(&self, ui: &mut Ui, pal: &Palette) -> Option<Act> {
        // Room for the picture of every link, whatever the display scales by.
        const SIDE: f32 = 288.0;
        if let Self::Showing(Code {
            picture: Some(picture),
            ..
        }) = self
        {
            heard(&qr_card(ui, picture, SIDE, "QR code for linking a device"));
            return None;
        }
        let (card, _) = ui.allocate_exact_size(Vec2::splat(SIDE), Sense::hover());
        if !matches!(self, Self::Linked(_)) {
            let line = egui::Stroke::new(1.0_f32, pal.border);
            let radius = crate::theme::CARD_RADIUS;
            let inside = egui::StrokeKind::Inside;
            ui.painter().rect_stroke(card, radius, line, inside);
        }
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(card.shrink(24.0)));
        let again = |label| {
            move |ui: &mut Ui| {
                let again = Button::primary(label).show(ui, pal).clicked();
                again.then_some(Act::Again)
            }
        };
        match self {
            Self::Closed(_) | Self::Showing(_) => None,
            Self::Asking => {
                waiting(ui, pal, "Making a code", "", |_| {});
                None
            }
            Self::Failed(error) => {
                let why = not_issued(*error);
                outcome(ui, pal, (Icon::Warning, pal.amber), why, again("Try again"))
            }
            Self::Ended => {
                let over = "This code no longer works.";
                outcome(
                    ui,
                    pal,
                    (Icon::Clock, pal.text_dim),
                    over,
                    again("New code"),
                )
            }
            Self::Linked(name) => {
                let linked = format!("{name} is linked.");
                outcome(ui, pal, (Icon::Check, pal.green), &linked, |_| None)
            }
        }
    }
}

/// The code to type, and its link. They keep their place without a code.
fn code_row(ui: &mut Ui, pal: &Palette, code: Option<&Code>) {
    const HEIGHT: f32 = 36.0;
    let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    row(ui, space, Align::Center, |ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        let font = FontId::new(28.0, mono());
        let shown = code.map_or("00000-00000", |code| &code.shown);
        let line = ui
            .painter()
            .layout_no_wrap(shown.to_owned(), font, pal.text_bright);
        let (place, response) = ui.allocate_exact_size(line.size(), Sense::hover());
        if code.is_some() {
            ui.painter().galley(place.min, line, pal.text_bright);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, shown));
        }
        ui.add_enabled_ui(code.is_some(), |ui| {
            CopyButton::new("Copy link", code.map_or("", |code| &code.link)).show(ui, pal);
        });
    });
}

/// Why the server made no code.
fn not_issued(error: GroupError) -> &'static str {
    match error {
        GroupError::Forbidden => {
            "Join a group or accept a direct message first. Then there is something to share with \
             another device."
        }
        _ => explanation(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{groups::demo::device_key, ui::testing::Bench};
    use egui::accesskit::Role;

    const ORIGIN: &str = "https://clarity.example";

    /// What the sheet shows, or keeps while it is closed.
    fn state(sheet: &LinkSheet) -> String {
        match sheet {
            LinkSheet::Closed(None) => "closed".into(),
            LinkSheet::Closed(Some(code)) => format!("closed, {}", code.shown),
            LinkSheet::Asking => "asking".into(),
            LinkSheet::Failed(error) => format!("{error:?}"),
            LinkSheet::Showing(code) => code.shown.clone(),
            LinkSheet::Ended => "ended".into(),
            LinkSheet::Linked(name) => format!("{name} is linked"),
        }
    }

    /// The server answers with this code.
    fn issue(sheet: &mut LinkSheet, code: &str, now: Instant) {
        sheet.issued(format!("id {code}"), code.into(), ORIGIN.into(), now);
    }

    /// What the server says about a code, which is over without this.
    fn link(code: &str, used_by: Option<String>) -> DeviceLink {
        let id = format!("id {code}");
        DeviceLink { id, used_by }
    }

    fn showing() -> LinkSheet {
        let mut sheet = LinkSheet::default();
        sheet.open();
        assert_eq!(state(&sheet), "asking");
        issue(&mut sheet, "K7QM4RTX9P", Instant::now());
        assert_eq!(state(&sheet), "K7QM4-RTX9P");
        sheet
    }

    #[test]
    fn a_device_that_came_in_with_the_code_is_named() {
        let named = DeviceName {
            public_key: device_key(1),
            name: "Pixel 9, Chrome".into(),
        };
        let devices = Device::list(vec![device_key(0), device_key(1)], Some(vec![named]));
        let mut sheet = showing();
        sheet.listed(&devices, Some(&link("K7QM4RTX9P", None)));
        assert_eq!(state(&sheet), "K7QM4-RTX9P", "nobody came in yet");
        sheet.listed(&devices, Some(&link("K7QM4RTX9P", Some(device_key(1)))));
        assert_eq!(state(&sheet), "Pixel 9, Chrome is linked");
        // Nothing takes that away again but the user.
        sheet.listed(&devices, None);
        sheet.open();
        sheet.again();
        assert_eq!(state(&sheet), "Pixel 9, Chrome is linked");
        sheet.close();
        sheet.open();
        assert_eq!(state(&sheet), "asking", "a code works once");
    }

    #[test]
    fn a_code_that_is_over_makes_room_for_a_new_one() {
        // It ran out, or a newer one was made elsewhere.
        for left in [None, Some(link("ANOTHER234", None))] {
            let mut sheet = showing();
            sheet.listed(&[], left.as_ref());
            assert_eq!(state(&sheet), "ended");
            sheet.again();
            assert_eq!(state(&sheet), "asking");
            issue(&mut sheet, "ZZZZZ22222", Instant::now());
            assert_eq!(state(&sheet), "ZZZZZ-22222");
        }
        let mut sheet = showing();
        sheet.listed(&[], None);
        sheet.close();
        assert_eq!(state(&sheet), "closed");
    }

    #[test]
    fn a_code_that_was_refused_is_asked_for_again_on_request() {
        let mut sheet = LinkSheet::default();
        sheet.open();
        sheet.refused(GroupError::RateLimited);
        assert_eq!(state(&sheet), "RateLimited");
        // Nothing else moves it.
        issue(&mut sheet, "K7QM4RTX9P", Instant::now());
        sheet.listed(&[], None);
        assert_eq!(state(&sheet), "RateLimited");
        sheet.again();
        assert_eq!(state(&sheet), "asking");
        sheet.refused(GroupError::Unavailable);
        sheet.close();
        assert_eq!(state(&sheet), "closed");
    }

    #[test]
    fn a_closed_sheet_keeps_its_code_only_as_long_as_that_works() {
        let mut sheet = showing();
        sheet.close();
        assert_eq!(state(&sheet), "closed, K7QM4-RTX9P");
        sheet.listed(&[], Some(&link("K7QM4RTX9P", None)));
        sheet.close();
        sheet.open();
        assert_eq!(state(&sheet), "K7QM4-RTX9P", "the same one");
        for over in [None, Some(link("K7QM4RTX9P", Some(device_key(0))))] {
            let mut sheet = showing();
            sheet.close();
            sheet.listed(&[], over.as_ref());
            assert_eq!(state(&sheet), "closed");
        }
        // Closed before the server answered. The answer opens nothing.
        let mut sheet = LinkSheet::default();
        sheet.open();
        sheet.close();
        issue(&mut sheet, "K7QM4RTX9P", Instant::now());
        sheet.refused(GroupError::Unavailable);
        assert_eq!(state(&sheet), "closed");
    }

    #[test]
    fn the_app_looks_every_three_seconds_while_a_device_can_come_in() {
        let mut sheet = LinkSheet::default();
        let now = Instant::now();
        assert_eq!(sheet.look(now), None);
        sheet.open();
        assert_eq!(sheet.look(now), None, "there is no code yet");
        issue(&mut sheet, "K7QM4RTX9P", now);
        let second = Duration::from_secs(1);
        assert_eq!(sheet.look(now), Some((false, LOOK)));
        assert_eq!(sheet.look(now + second), Some((false, LOOK - second)));
        assert_eq!(sheet.look(now + LOOK), Some((true, LOOK)));
        assert_eq!(sheet.look(now + LOOK), Some((false, LOOK)), "once");
        // Somebody may type the code after the sheet closed.
        sheet.close();
        assert_eq!(sheet.look(now + 3 * LOOK), Some((true, LOOK)));
        sheet.listed(&[], None);
        assert_eq!(sheet.look(now + 9 * LOOK), None);
    }

    #[test]
    fn a_code_shows_for_people_and_for_a_camera() {
        let code = |origin: &str| {
            Code::new(
                "id".into(),
                "K7QM4RTX9P".into(),
                origin.into(),
                Instant::now(),
            )
        };
        let here = code(ORIGIN);
        assert_eq!(here.shown, "K7QM4-RTX9P");
        let link = AppLink::Device {
            origin: ORIGIN.into(),
            code: "K7QM4RTX9P".into(),
        };
        assert_eq!(here.link, link.to_string());
        assert_eq!(AppLink::parse(&here.link), Some(link));
        let picture = here.picture.expect("a short address");
        assert_eq!(
            Some(picture.rows),
            qr::encode(here.link.as_bytes()).map(|c| c.rows)
        );
        // No picture is better than one that no camera reads.
        let far = code(&format!("https://{}.example", "a".repeat(200)));
        assert!(far.picture.is_none() && far.link.ends_with("/link#K7QM4RTX9P"));
    }

    #[test]
    fn the_sheet_fits_the_smallest_window_and_stands_still_while_codes_come_and_go() {
        let last = "That device can read your direct messages and do everything you can in your \
                    groups. You can remove it here at any time.";
        let show = |ui: &mut Ui, sheet: &mut LinkSheet| {
            sheet.show(ui.ctx(), &Palette::clarity());
        };
        let mut bench = Bench::sized(vec2(940.0, 600.0), LinkSheet::Asking, show);
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            bench.scale = scale;
            let mut place = |sheet| {
                bench.state = sheet;
                bench.step(vec![]);
                bench.step(vec![]);
                let sheet = bench.get_as(Role::Dialog, "Link a device").rect;
                let (_, words, clip) = bench.texts().into_iter().find(|(t, ..)| t == last).unwrap();
                assert!(clip.contains_rect(words), "{words} is cut at {scale}");
                assert!(words.bottom() < sheet.bottom() - 16.0);
                sheet
            };
            let asking = place(LinkSheet::Asking);
            for (n, version) in [(1, 3), (10, 3), (24, 4), (45, 5), (60, 6)] {
                let origin = format!("https://{}.example", "a".repeat(n));
                let code = Code::new("id".into(), "K7QM4RTX9P".into(), origin, Instant::now());
                assert_eq!(
                    code.picture.as_ref().map(|picture| picture.version),
                    Some(version)
                );
                let shown = place(LinkSheet::Showing(code));
                assert!(
                    (shown.size() - asking.size()).length() < 1.0,
                    "{shown} at {scale}"
                );
            }
            for sheet in [LinkSheet::Failed(GroupError::Unavailable), LinkSheet::Ended] {
                assert_eq!(place(sheet), asking);
            }
        }
    }

    #[test]
    fn a_device_goes_by_its_name_or_else_by_its_code() {
        let name = |n: usize, name: &str| DeviceName {
            public_key: device_key(n),
            name: name.into(),
        };
        let names = vec![
            name(1, " Pixel 9,  Chrome\u{202e} "),
            name(2, "\u{200b}"),
            name(7, "Somebody else"),
        ];
        let keys: Vec<_> = (0..3).map(device_key).collect();
        let code = |n: usize| friend_code(&device_key(n));
        let devices = Device::list(keys.clone(), Some(names));
        let called: Vec<_> = devices.iter().map(Device::called).collect();
        assert_eq!(called, [code(0), "Pixel 9, Chrome".into(), code(2)]);
        assert!(code(0).starts_with("clr-"));
        for bare in Device::list(keys, None) {
            assert_eq!(bare.called(), friend_code(&bare.key));
        }
        assert_eq!(Device::name_of(&devices, &device_key(1)), "Pixel 9, Chrome");
        assert_eq!(Device::name_of(&devices, &device_key(7)), code(7));
    }
}
