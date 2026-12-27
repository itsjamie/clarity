//! What can be done with a shared screen: the same controls, words and keys in a call and in a room,
//! over the picture and on the bar below it, alone, and in a window of its own.

use egui::{Key, PointerButton, Response, Ui};

use crate::{
    icons::Icon,
    placement::Placement,
    theme::Palette,
    ui::{
        IconButton, Kind, MenuItem, Size, menu, menu_danger, menu_separator, mono_text, plain,
        popover, switch_row,
    },
    volume::{Sound, Volume, VolumeRow},
};

/// What can be done with a shared screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Fill the display, or stop that.
    FullScreen,
    PopOut,
    PictureInPicture,
    BringBack,
    KeepOnTop,
    Sound(Sound),
    /// Ask for a smaller picture, or stop that.
    Save,
    /// Stop watching, or leave.
    Stop,
}

/// Where the controls stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Over the picture, on the shade of a [`crate::ui::PictureBar`].
    Over,
    /// On a bar of the page.
    Bar,
}

/// Native video in a room is drawn by the system below the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Call,
    Room,
    NativeRoom,
}

/// How many controls fit. The menu for a right click has all of them in any case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fits {
    /// The volume has a slider among the buttons.
    All,
    Buttons,
    /// What is used least is behind "More".
    Few,
    /// Four or fewer buttons over a small tile.
    Compact,
    /// Only the menu and, where possible, picture in picture.
    Tiny,
}

impl Fits {
    /// Over a picture that is so wide.
    pub fn over(width: f32) -> Self {
        match width {
            640.0.. => Self::All,
            360.0.. => Self::Buttons,
            _ => Self::Few,
        }
    }
}

/// A shared screen, as far as its tools go.
pub struct Tools<'a> {
    /// Whose screen it is.
    pub name: &'a str,
    /// There is something to see. Without it only the place can change.
    pub picture: bool,
    pub placement: Placement,
    /// None while it has no sound.
    pub sound: Option<Volume>,
    /// A smaller picture was asked for.
    pub saving: bool,
    /// The picture is smaller than it could be, for another reason.
    pub reduced: bool,
    /// The picture in numbers, see [`readout`].
    pub readout: Option<String>,
    pub home: Home,
    /// What ends it.
    pub stop: (Icon, &'a str),
}

const POP_OUT: &str = "Open in a window";
const PIP: &str = "Picture in picture";
const KEEP: &str = "Keep on top";
/// What asks for a smaller picture.
pub const SAVE: &str = "Save bandwidth";
/// What the settings of a picture are called.
pub const QUALITY: &str = "Picture quality";

/// A control for a picture.
pub fn button(at: Look, icon: Icon, label: &str) -> IconButton<'_> {
    let button = IconButton::new(icon, label);
    match at {
        Look::Over => button.kind(Kind::Over),
        Look::Bar => button.kind(Kind::Neutral).size(Size::Large.height()),
    }
}

/// Whether somebody chose a picture itself with Enter or a screen reader. Nobody expects that of
/// Space, which pauses a film.
pub fn pressed(ui: &Ui, picture: &Response) -> bool {
    let space = ui.input(|input| input.key_pressed(Key::Space));
    picture.clicked() && !picture.clicked_by(PointerButton::Primary) && !space
}

/// The picture in one line, and the way it comes in another. What nobody has measured is left out.
/// `loss` is in percent.
pub fn readout(
    (width, height): (u32, u32),
    fps: Option<u32>,
    kbps: Option<u32>,
    loss: Option<f64>,
) -> String {
    let line = |parts: [Option<String>; 2]| {
        let parts: Vec<_> = parts.into_iter().flatten().collect();
        parts.join(" · ")
    };
    let picture = line([
        Some(format!("{width}×{height}")),
        fps.map(|fps| format!("{fps} fps")),
    ]);
    let way = line([
        kbps.map(|kbps| format!("{kbps} kbps")),
        loss.map(|loss| format!("{loss:.1}% loss")),
    ]);
    match way.is_empty() {
        true => picture,
        false => format!("{picture}\n{way}"),
    }
}

/// What fills the display, or gives it back.
fn full_screen(full: bool) -> (Icon, &'static str) {
    match full {
        true => (Icon::Collapse, "Leave full screen"),
        false => (Icon::Expand, "Full screen"),
    }
}

impl Tools<'_> {
    /// The controls in a row. `more` adds what only this place has. Below a picture there is a
    /// button of its own for [`Self::stop`].
    pub fn show(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        (at, fits): (Look, Fits),
        more: impl FnOnce(&mut Ui),
    ) -> Option<Act> {
        let mut act = None;
        if self.picture {
            if fits != Fits::Tiny {
                act = self.sound(ui, pal, (at, fits));
            }
            if matches!(fits, Fits::Few | Fits::Compact | Fits::Tiny) {
                let trigger = button(at, Icon::More, "More").show(ui, pal);
                menu(ui, pal, &trigger, |ui| {
                    act = self.menu(ui, pal).or(act.take());
                });
            } else {
                let mut trigger = button(at, Icon::Signal, QUALITY);
                if self.reduced {
                    trigger = trigger.color(pal.amber);
                }
                let trigger = trigger.show(ui, pal);
                let quality = popover(ui, pal, &trigger, 280.0, |ui| self.quality(ui, pal));
                act = quality.flatten().or(act);
            }
        }
        more(ui);
        let mut tool = |ui: &mut Ui, button: IconButton, does: Act| {
            if button.show(ui, pal).clicked() {
                act = Some(does);
            }
        };
        if let Placement::Window(window) = self.placement {
            let pin = button(at, Icon::Pin, KEEP).pressed(window.on_top);
            tool(ui, pin, Act::KeepOnTop);
        }
        if !matches!(fits, Fits::Compact | Fits::Tiny) {
            let (icon, label) = full_screen(self.placement.full());
            let fill = button(at, icon, label).shortcut("F11");
            tool(ui, fill, Act::FullScreen);
        }
        if matches!(self.placement, Placement::Window(_)) {
            let back = self.back_label();
            tool(ui, button(at, Icon::ArrowLeft, &back), Act::BringBack);
        } else if self.picture {
            if self.home == Home::Call && (fits != Fits::Tiny || ui.max_rect().width() >= 68.0) {
                tool(
                    ui,
                    button(at, Icon::PictureInPicture, PIP),
                    Act::PictureInPicture,
                );
            }
            if self.home != Home::NativeRoom && matches!(fits, Fits::All | Fits::Buttons) {
                tool(ui, button(at, Icon::Popout, POP_OUT), Act::PopOut);
            }
            if at == Look::Over && fits != Fits::Tiny {
                let (icon, label) = self.stop;
                tool(ui, button(at, icon, label), Act::Stop);
            }
        }
        act
    }

    fn sound(&self, ui: &mut Ui, pal: &Palette, (at, fits): (Look, Fits)) -> Option<Act> {
        let volume = self.sound?;
        let label = self.volume_label();
        let row = VolumeRow::screen(&label, volume);
        let sound = match (fits, at) {
            (Fits::All, Look::Over) => row.over_picture().show(ui, pal, 170.0),
            (Fits::All, Look::Bar) => row.show(ui, pal, 150.0),
            (Fits::Buttons | Fits::Few | Fits::Compact | Fits::Tiny, _) => {
                let icon = match volume.silent() {
                    true => Icon::SpeakerOff,
                    false => Icon::Speaker,
                };
                let trigger = button(at, icon, "Volume").show(ui, pal);
                popover(ui, pal, &trigger, 240.0, |ui| {
                    row.show(ui, pal, ui.available_width())
                })
                .flatten()
            }
        };
        sound.map(Act::Sound)
    }

    /// The same in a menu, for a right click and for Shift+F10.
    pub fn menu(&self, ui: &mut Ui, pal: &Palette) -> Option<Act> {
        let mut act = None;
        let mut item = |item: MenuItem, does: Act| {
            if item.show(ui, pal).clicked() {
                act = Some(does);
            }
        };
        let (icon, label) = full_screen(self.placement.full());
        let fill = MenuItem::new(label).icon(icon).caption("F11");
        item(fill, Act::FullScreen);
        if let Placement::Window(window) = self.placement {
            let back = self.back_label();
            item(MenuItem::new(&back).icon(Icon::ArrowLeft), Act::BringBack);
            let pin = MenuItem::new(KEEP).checked(window.on_top);
            item(pin, Act::KeepOnTop);
        } else if self.home != Home::NativeRoom {
            item(
                MenuItem::new(PIP).icon(Icon::PictureInPicture),
                Act::PictureInPicture,
            );
            item(MenuItem::new(POP_OUT).icon(Icon::Popout), Act::PopOut);
        }
        item(MenuItem::new(SAVE).checked(self.saving), Act::Save);
        if let Some(volume) = self.sound {
            let mute = MenuItem::new("Mute this screen").checked(volume.muted());
            item(mute, Act::Sound(Sound::Mute));
        }
        menu_separator(ui, pal);
        let (icon, label) = self.stop;
        if menu_danger(ui, pal, Some(icon), label).clicked() {
            act = Some(Act::Stop);
        }
        act
    }

    /// The numbers, for people who look for them, and what can be done about them.
    fn quality(&self, ui: &mut Ui, pal: &Palette) -> Option<Act> {
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some(readout) = &self.readout {
            ui.add(plain(mono_text(readout, 12.0, pal.text_muted)).wrap());
        }
        let sub = "A smaller picture, for a slow connection.";
        switch_row(ui, pal, self.saving, SAVE, sub).then_some(Act::Save)
    }

    /// The name of the slider.
    pub fn volume_label(&self) -> String {
        format!("Volume of {}'s screen", self.name)
    }

    fn back_label(&self) -> String {
        match self.home {
            Home::Call => "Bring back to the call",
            Home::Room | Home::NativeRoom => "Bring back to the room",
        }
        .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_that_nobody_has_measured_are_left_out() {
        let size = (640, 360);
        let all = readout(size, Some(26), Some(980), Some(0.7));
        assert_eq!(all, "640×360 · 26 fps\n980 kbps · 0.7% loss");
        let new = readout(size, Some(26), Some(980), None);
        assert_eq!(new, "640×360 · 26 fps\n980 kbps");
        assert_eq!(readout(size, None, None, None), "640×360");
    }
}
