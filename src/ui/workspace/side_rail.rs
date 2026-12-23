//! The rail down the chart window's right edge: what opens beside the charts. Top to bottom: the
//! price alerts, the Object tree and Market Flow. It is the shared bar engine's column
//! ([`bar::show_column`]), so its buttons look like the toolbar's.

use crate::i18n::{tr, tr_n};
use crate::ui::icons::Icon;
use crate::ui::kit::bar;
use crate::ui::shortcut;
use eframe::egui::Ui;

#[derive(Clone, Copy, Debug)]
pub struct SideRailInput {
    /// Alerts that fired since the list was last looked at.
    pub unseen_alerts: usize,
    pub object_tree_visible: bool,
    /// There is a chart to list the objects of (or a tree to close).
    pub can_list_objects: bool,
    pub market_flow_visible: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SideRailAction {
    /// Open the price alerts window.
    OpenAlerts,
    ToggleObjectTree,
    ToggleMarketFlow,
}

type Item = bar::Item<SideRailAction, ()>;
type Button = bar::Button<SideRailAction, ()>;

pub fn show(ui: &mut Ui, input: &SideRailInput) -> Vec<SideRailAction> {
    bar::show_column(ui, &items(input), |_, (), _, _| {})
}

fn items(input: &SideRailInput) -> Vec<Item> {
    let mut alerts = Button::new("alerts", tr!("View Price Alerts"))
        .icon(Icon::Bell)
        .badge(input.unseen_alerts)
        .on_click(SideRailAction::OpenAlerts);
    if input.unseen_alerts > 0 {
        alerts.access = Some(tr_n!(
            input.unseen_alerts,
            "View Price Alerts, {count} new",
            "View Price Alerts, {count} new"
        ));
    }
    let tree_hint = shortcut::OBJECT_TREE.label();
    let object_tree_tip = if input.object_tree_visible {
        tr!("Hide object tree ({shortcut})", shortcut = tree_hint)
    } else {
        tr!("Show object tree ({shortcut})", shortcut = tree_hint)
    };
    let market_flow_tip = if input.market_flow_visible {
        tr!("Hide Market Flow")
    } else {
        tr!("Show Market Flow")
    };
    vec![
        Item::Button(alerts),
        Item::Button(
            Button::new("object-tree", object_tree_tip)
                .icon(Icon::Layers)
                .active(input.object_tree_visible)
                .enabled(input.can_list_objects)
                .on_click(SideRailAction::ToggleObjectTree),
        ),
        Item::Button(
            Button::new("market-flow", market_flow_tip)
                .icon(Icon::Flame)
                .active(input.market_flow_visible)
                .on_click(SideRailAction::ToggleMarketFlow),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Rect, pos2, vec2};

    /// Clicks the middle of the `n`th button and returns what the rail asked for.
    fn click(input: &SideRailInput, n: usize) -> Vec<SideRailAction> {
        let ctx = egui::Context::default();
        let size = vec2(bar::COLUMN_WIDTH, 400.0);
        let mut centres = Vec::new();
        let mut asked = Vec::new();
        let mut time = 0.0;
        for step in 0..5 {
            let at = centres.get(n).copied().unwrap_or_default();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let events = match step {
                2 => vec![egui::Event::PointerMoved(at)],
                3 => vec![button(true)],
                4 => vec![button(false)],
                _ => vec![],
            };
            time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                centres = bar::column_geometry(ui, &items(input))
                    .into_iter()
                    .map(|placed| pos2(size.x / 2.0, (placed.from + placed.to) / 2.0))
                    .collect();
                asked.extend(show(ui, input));
            });
            output.textures_delta.clear();
        }
        asked
    }

    #[test]
    fn each_button_asks_for_its_panel_and_the_tree_needs_a_chart() {
        let mut input = SideRailInput {
            unseen_alerts: 2,
            object_tree_visible: false,
            can_list_objects: true,
            market_flow_visible: false,
        };
        assert_eq!(click(&input, 0), [SideRailAction::OpenAlerts]);
        assert_eq!(click(&input, 1), [SideRailAction::ToggleObjectTree]);
        assert_eq!(click(&input, 2), [SideRailAction::ToggleMarketFlow]);
        input.can_list_objects = false;
        assert!(click(&input, 1).is_empty());
    }
}
