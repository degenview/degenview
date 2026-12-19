//! The Events page: what the chart marks along its foot, and why there is nothing to mark. A
//! share's chart offers its company's events, a market of currencies the releases of their
//! economies, as TradingView's page does.

use super::ChartSettingsContext;
use super::canvas::dash_picker;
use super::style::color_control;
use crate::i18n::tr;
use crate::model::calendar;
use crate::model::chart::events::EventMarkers;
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
            "Mark events along the bottom of the chart. Prices are not changed."
        )),
    );
    ui.spacing_mut().item_spacing.y = 8.0;
    // The page is offered to a US stock and to a market of currencies, and to no other.
    let releases = calendar::offered(c.source, c.symbol);
    let events = &mut c.card.appearance_mut().canvas.events;
    if releases {
        release_card(ui, events);
        if events.economic && c.calendar_failed {
            note(ui, tr!("The economic calendar could not be loaded."));
        }
    } else {
        company_cards(ui, events);
        for error in c.events_errors {
            note(ui, message::error(error));
        }
    }
}

fn company_cards(ui: &mut Ui, events: &mut EventMarkers) {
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
}

/// The releases of the market's economies, and under them what only matters while they are on.
fn release_card(ui: &mut Ui, events: &mut EventMarkers) {
    let on = events.economic;
    let EventMarkers {
        economic,
        economic_only_future: only_future,
        economic_breaks: breaks,
        ..
    } = events;
    let title = tr!("Events breaks");
    let below = on.then_some(|ui: &mut Ui| {
        card::sub_row(ui, tr!("Only future events"), None, |ui| {
            card::switch(ui, only_future);
        });
        card::sub_row(ui, title, None, |ui| {
            card::switch(ui, &mut breaks.visible);
            if breaks.visible {
                dash_picker(ui, &mut breaks.dash);
                let default = theme::event_break().to_srgba_unmultiplied();
                color_control(ui, title, &mut breaks.color, default);
            }
        });
    });
    card::card_below(
        ui,
        Icon::Calendar,
        tr!("Economic events"),
        Some(tr!(
            "A flag at each important release of the economies behind the market's currencies."
        )),
        card::CONTROL_RESERVE,
        |ui| {
            card::switch(ui, economic);
        },
        below,
    );
}

fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.add_space(6.0);
    ui.add(
        eframe::egui::Label::new(kit::text(
            text,
            kit::size::CALLOUT,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}
