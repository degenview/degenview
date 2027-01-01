//! Screen-reader labels for hand-painted and icon-only widgets.
//!
//! egui's accesskit integration (`eframe`'s `accesskit` feature) already names text
//! buttons, checkboxes, sliders, collapsing headers and plain labels from their on-screen
//! text. This module fills the gaps: painter regions (the candle canvas) and buttons whose
//! visible glyph (`×`, `🔔`, `/`) is not a useful spoken name.

use eframe::egui::{Response, Role, WidgetInfo};

/// Attach a spoken name to a widget response, defaulting to a button.
///
/// The label is registered against the response's `Id` and may be read in a later frame, so
/// pass an owned `String` or a `&'static str` rather than a temporary.
pub fn label(response: Response, text: impl Into<String>) -> Response {
    label_as(response, Role::Button, text)
}

/// [`label`] with an explicit [`Role`], for panels, images, links and other regions.
pub fn label_as(response: Response, role: Role, text: impl Into<String>) -> Response {
    let text = text.into();
    let enabled = response.enabled();
    response.widget_info(move || WidgetInfo::labeled(role, enabled, text.clone()));
    response
}

/// [`label_as`] for a widget that is on or off (a star, a lit tool button): the state is told to the
/// screen reader. A checkbox registered without one reads as indeterminate, so one that is drawn
/// checked or not must come through here.
pub fn selected_as(
    response: Response,
    role: Role,
    text: impl Into<String>,
    selected: bool,
) -> Response {
    let text = text.into();
    let enabled = response.enabled();
    response.widget_info(move || WidgetInfo::selected(role, enabled, selected, text.clone()));
    response
}

/// The accessibility tree a test reads: that of the latest frame that sent one.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct AccessNodes {
    nodes:
        std::collections::HashMap<eframe::egui::accesskit::NodeId, eframe::egui::accesskit::Node>,
}

#[cfg(test)]
impl AccessNodes {
    /// Starts the tree updates on `ctx`; call before the first frame.
    pub(crate) fn start(ctx: &eframe::egui::Context) -> Self {
        ctx.enable_accesskit();
        Self::default()
    }

    /// Takes the frame's tree update, and drops its textures, which a test does not draw.
    pub(crate) fn absorb(&mut self, mut output: eframe::egui::FullOutput) {
        output.textures_delta.clear();
        if let Some(update) = output.platform_output.accesskit_update {
            // An update is egui's whole tree: what is not in it is gone from the screen.
            self.nodes = update.nodes.into_iter().collect();
        }
    }

    /// The node an app named `label` (its toggled state is `node.toggled()`). A [`Role::Label`]
    /// carries its text as its value, which is matched as well.
    pub(crate) fn find(&self, label: &str) -> Option<&eframe::egui::accesskit::Node> {
        self.nodes
            .values()
            .find(|node| node.label() == Some(label) || node.value() == Some(label))
    }

    /// Where every button named `label` is, and whether it can be pressed, in no stated order. A
    /// button that is off is known by not taking a click: few of them say that they are disabled.
    pub(crate) fn buttons(&self, label: &str) -> Vec<(eframe::egui::Rect, bool)> {
        use eframe::egui::{Rect, accesskit::Action, pos2};
        self.nodes
            .values()
            .filter(|node| node.role() == Role::Button && node.label() == Some(label))
            .filter_map(|node| {
                let bounds = node.bounds()?;
                let rect = Rect::from_min_max(
                    pos2(bounds.x0 as f32, bounds.y0 as f32),
                    pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                Some((
                    rect,
                    node.supports_action(Action::Click) && !node.is_disabled(),
                ))
            })
            .collect()
    }
}
