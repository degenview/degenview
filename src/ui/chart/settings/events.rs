//! The Events page: which corporate events the chart marks, and why there are none to mark.

use super::ChartSettingsContext;
use crate::i18n::tr;
use crate::ui::fundamentals::message;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::Ui;

pub(super) fn events_page(ui: &mut Ui, c: &mut ChartSettingsContext) {
    card::section_title(
        ui,
        tr!("Events"),
        Some(tr!(
            "Mark corporate events along the bottom of the chart. Prices are not changed."
        )),
    );
    ui.spacing_mut().item_spacing.y = 8.0;
    let events = &mut c.card.appearance_mut().canvas.events;
    card::card(
        ui,
        Icon::Calendar,
        tr!("Earnings"),
        Some(tr!("An E on each day a company's results became public.")),
        |ui| {
            card::switch(ui, &mut events.earnings);
        },
    );
    card::card(
        ui,
        Icon::Calendar,
        tr!("Dividends"),
        Some(tr!(
            "A D on each day the shares first trade without a dividend."
        )),
        |ui| {
            card::switch(ui, &mut events.dividends);
        },
    );
    card::card(
        ui,
        Icon::Calendar,
        tr!("Splits"),
        Some(tr!("An S on each day the shares first trade split.")),
        |ui| {
            card::switch(ui, &mut events.splits);
        },
    );
    for error in c.events_errors {
        ui.add_space(6.0);
        ui.add(
            eframe::egui::Label::new(kit::text(
                message::error(error),
                kit::size::CALLOUT,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    }
}
