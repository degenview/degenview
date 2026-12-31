//! The Events page: what the chart marks along its foot, and why there is nothing to mark. A US
//! share's chart offers its company's events; any market of an economy its releases, off by
//! default on shares and cash indices.

use super::ChartSettingsContext;
use super::canvas::dash_picker;
use super::style::color_control;
use crate::i18n::tr;
use crate::model::chart::events::EventMarkers;
use crate::service::news::subject_of;
use crate::ui::fundamentals::message;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use degenview_calendar::concern::{self, Offer};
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
    // A US stock has its company's events; any market of an economy has its releases.
    let company = c.source.is_us_stock(c.symbol);
    let offer = concern::offered(c.source, c.symbol);
    let events = &mut c.card.appearance_mut().canvas.events;
    if company {
        company_cards(ui, events);
        for error in c.events_errors {
            note(ui, message::error(error));
        }
    }
    if let Some(offer) = offer {
        release_card(ui, events, offer);
        if events.resolved(Some(offer)).economic && c.calendar_failed {
            note(ui, tr!("The economic calendar could not be loaded."));
        }
    }
    if subject_of(c.source, c.symbol).is_some() {
        card::card(
            ui,
            Icon::Newspaper,
            tr!("Latest news"),
            Some(tr!(
                "A lightning bolt on the newest bar when a story about the market is less than a day old."
            )),
            |ui| {
                card::switch(ui, &mut c.card.appearance_mut().canvas.events.latest_news);
            },
        );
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
fn release_card(ui: &mut Ui, events: &mut EventMarkers, offer: Offer) {
    let on = events.resolved(Some(offer)).economic;
    let EventMarkers {
        economic,
        economic_on_stocks,
        economic_medium: medium,
        economic_only_future: only_future,
        economic_breaks: breaks,
        ..
    } = events;
    let switch = match offer {
        Offer::Marked => economic,
        Offer::OnRequest => economic_on_stocks,
    };
    let title = tr!("Events breaks");
    let below = on.then_some(|ui: &mut Ui| {
        card::sub_row(
            ui,
            tr!("Medium-importance releases"),
            Some(tr!("Marked in amber; the important ones are red.")),
            |ui| {
                card::switch(ui, medium);
            },
        );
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
            card::switch(ui, switch);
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
