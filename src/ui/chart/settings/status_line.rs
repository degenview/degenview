//! The Status line page of the chart settings: what the values line and the indicator legend
//! write. Each switch writes straight into the chart's canvas, as the Canvas page's do.

use crate::i18n::tr;
use crate::model::chart::canvas::StatusItem;
use crate::ui::chart::card::ChartCard;
use crate::ui::icons::Icon;
use crate::ui::settings::card;
use eframe::egui::{Frame, Margin, Ui};

/// How far a switch nested under another sits in from it.
const NEST_INDENT: i8 = 24;

pub fn page(ui: &mut Ui, chart: &mut ChartCard) {
    ui.spacing_mut().item_spacing.y = 8.0;
    let mut appearance = chart.appearance();
    let rows = [
        (
            StatusItem::ChartValues,
            tr!("Chart values"),
            tr!(
                "Open, high, low and close above the chart, for the bar under the crosshair or else the last one."
            ),
        ),
        (
            StatusItem::BarChange,
            tr!("Bar change values"),
            tr!("How far the bar moved, beside the chart's title."),
        ),
        (
            StatusItem::Titles,
            tr!("Indicator titles"),
            tr!("Each indicator's name in the legend, with its inputs."),
        ),
        (
            StatusItem::Inputs,
            tr!("Indicator inputs"),
            tr!("The settings an indicator is computed with, after its name."),
        ),
        (
            StatusItem::Values,
            tr!("Indicator values"),
            tr!("Each indicator's readings, in the colours it draws with."),
        ),
    ];
    for (item, title, hint) in rows {
        let mut on = appearance.canvas.shows(item);
        let indent = Margin {
            left: item.parent().map_or(0, |_| NEST_INDENT),
            ..Margin::ZERO
        };
        let applies = appearance.canvas.applies(item);
        Frame::NONE.inner_margin(indent).show(ui, |ui| {
            ui.add_enabled_ui(applies, |ui| {
                card::card(ui, Icon::Eye, title, Some(hint), |ui| {
                    card::switch(ui, &mut on);
                });
            });
        });
        if on != appearance.canvas.shows(item) {
            appearance.canvas.toggle(item);
            chart.set_appearance(appearance);
        }
    }
}
