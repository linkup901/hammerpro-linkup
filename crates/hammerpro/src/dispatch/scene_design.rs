//! CSEET Sequence Preview, the design side: the test player of the editor views.

use hp_app::Action;

use super::Package;
use crate::app::HammerProApp;

pub(crate) struct SceneDesign;

const HANDLED: &[Action] = &[Action::ToggleTestPlayer];

impl Package for SceneDesign {
    fn handled(&self) -> &'static [Action] {
        HANDLED
    }

    fn handle(&self, app: &mut HammerProApp, ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::ToggleTestPlayer => hp_ui_viewports::design::toggle_player(&mut app.state),
            _ => return false,
        }
        ctx.request_repaint();
        true
    }
}
