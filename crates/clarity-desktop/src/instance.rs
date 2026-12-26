//! On Linux closing the window ends Clarity, so there is never a hidden copy to
//! bring back, and opening it again is left to the desktop.
use clarity_protocol::links::AppLink;
use std::{path::Path, sync::mpsc::Sender};

pub struct Running;

pub fn claim(_profile: &Path, _background: bool, _link: Option<&AppLink>) -> Option<Running> {
    Some(Running)
}

impl Running {
    pub fn show_on_request(
        &mut self,
        _ctx: &egui::Context,
        _hidden: bool,
        _links: Sender<AppLink>,
    ) {
    }

    pub fn leave(self) {}
}
