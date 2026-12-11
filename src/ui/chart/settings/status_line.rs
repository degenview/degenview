//! The Status line page of the chart settings: what the values line and the indicator legend
//! write. Each switch writes straight into the chart's canvas, as the Canvas page's do.

use crate::i18n::tr;
use crate::model::chart::canvas::StatusItem;
use crate::ui::chart::card::ChartCard;
use crate::ui::icons::Icon;
use crate::ui::settings::card;
use eframe::egui::Ui;
use std::cell::Cell;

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
    // A switch that needs another is a row inside that one's card.
    for &(item, title, hint) in rows.iter().filter(|row| row.0.parent().is_none()) {
        let children: Vec<_> = rows
            .iter()
            .filter(|row| row.0.parent() == Some(item))
            .map(|&(child, title, hint)| {
                let applies = appearance.canvas.applies(child);
                (child, title, hint, applies, appearance.canvas.shows(child))
            })
            .collect();
        let mut on = appearance.canvas.shows(item);
        // Written by the card's control or by a row under it.
        let toggled = Cell::new(None);
        let below = (!children.is_empty()).then_some(|ui: &mut Ui| {
            for (child, title, hint, applies, mut on) in children {
                ui.add_enabled_ui(applies, |ui| {
                    card::sub_row(ui, title, Some(hint), |ui| {
                        if card::switch(ui, &mut on) {
                            toggled.set(Some(child));
                        }
                    });
                });
            }
        });
        card::card_below(
            ui,
            Icon::Eye,
            title,
            Some(hint),
            card::CONTROL_RESERVE,
            |ui| {
                if card::switch(ui, &mut on) {
                    toggled.set(Some(item));
                }
            },
            below,
        );
        if let Some(item) = toggled.get() {
            appearance.canvas.toggle(item);
            chart.set_appearance(appearance);
        }
    }
}
