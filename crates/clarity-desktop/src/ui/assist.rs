//! What the accessibility adapter of a platform cannot say yet.

use egui::{Context, FullOutput, accesskit};

/// Lets assistive technology on Windows press a control that opens something.
///
/// accesskit's Windows adapter (0.32) has no words for "collapsed" and "expanded". It takes the
/// press away from a control with such a state and gives nothing in exchange, so Voice Access and
/// Narrator find a menu button that they cannot use. Until the adapter learns the state, this
/// leaves it out on the way to Windows, and the role says that a menu opens.
pub struct PressableTriggers;

impl egui::Plugin for PressableTriggers {
    fn debug_name(&self) -> &'static str {
        "pressable triggers"
    }

    fn output_hook(&mut self, _ctx: &Context, output: &mut FullOutput) {
        let update = output.platform_output.accesskit_update.as_mut();
        for (_, node) in update.into_iter().flat_map(|update| &mut update.nodes) {
            if node.is_expanded().is_some() {
                node.clear_expanded();
                if node.has_popup() == Some(accesskit::HasPopup::Menu) {
                    node.set_role_description("menu button");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        icons::Icon,
        theme::Palette,
        ui::{IconButton, Select, menu, menu_item, popover, testing::Bench},
    };

    #[test]
    fn a_control_that_opens_something_can_be_pressed_through_windows() {
        let mut bench = Bench::new((), |ui, ()| {
            let pal = Palette::clarity();
            let more = IconButton::new(Icon::More, "More").show(ui, &pal);
            menu(ui, &pal, &more, |ui| {
                menu_item(ui, &pal, None, "Invite");
            });
            let quality = IconButton::new(Icon::Signal, "Picture quality").show(ui, &pal);
            popover(ui, &pal, &quality, 200.0, |ui| ui.label("Sharp"));
            Select::new("Quality").show(ui, &pal, &[(0, "Best"), (1, "Small")], 0);
        });
        let triggers = ["More", "Picture quality", "Quality"];
        for name in triggers {
            assert_eq!(bench.get(name).expanded, Some(false), "{name}: elsewhere");
        }
        bench.ctx.add_plugin(PressableTriggers);
        bench.step(vec![]);
        for name in triggers {
            let seen = bench.get(name);
            assert_eq!(seen.expanded, None, "{name}");
            assert!(seen.control, "{name}");
        }
        let said = |name| bench.get(name).role_text.as_deref();
        assert_eq!(said("More"), Some("menu button"));
        assert_eq!(said("Picture quality"), None);
        // Its open menu is still there to be read.
        bench.click("More");
        assert!(bench.has("Invite"));
    }
}
