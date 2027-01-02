//! What a dividend or split marker says when pointed at: every event it stands for, newest first.

use crate::i18n::{tr, tr_n};
use crate::model::chart::events::{EventKind, EventRef, new_york, text};
use crate::ui::fundamentals::financials::{Page, Place};
use crate::ui::fundamentals::{date, labels, link};
use crate::ui::{kit, theme};
use degenview_fundamentals::{
    CompanyFilings, CorporateActions, Day, Dividend, ResultsRelease, Split,
};
use degenview_market_core::market::session;
use eframe::egui::{Align, Layout, Ui};

/// How wide the popover is.
pub const WIDTH: f32 = 248.0;
/// Its inner margin.
pub const PADDING: i8 = 12;
/// The most events one popover spells out. A marker holds more only zoomed far out; zooming in
/// separates them.
const MAX_SHOWN: usize = 3;

/// What the events of a marker are read from.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    /// The market's ticker, as the buttons name it.
    pub symbol: &'a str,
    pub actions: Option<&'a CorporateActions>,
    pub company: Option<&'a CompanyFilings>,
    pub results: &'a [ResultsRelease],
}

/// The body for a marker's `events`. `today` is the New York date the chart stands at (a replay's
/// own): an event after it is still to come. Only a `pinned` popover can be clicked, so only it offers
/// links and the buttons into the Financials window. Returns the place there one asked for.
pub fn body(
    ui: &mut Ui,
    known: &Known,
    events: &[EventRef],
    today: Day,
    pinned: bool,
) -> Option<Place> {
    for (at, event) in events.iter().rev().take(MAX_SHOWN).enumerate() {
        if at > 0 {
            ui.add_space(8.0);
            kit::divider(ui);
            ui.add_space(8.0);
        }
        let upcoming = event.day > today;
        match event.kind {
            // A release has its own popover.
            EventKind::Economic | EventKind::News => {}
            EventKind::Earnings => {
                if let Some(release) = known.results.get(event.index) {
                    title(ui, results_title(release), upcoming);
                    results(ui, known.company, release, pinned);
                }
            }
            EventKind::Dividend => {
                let found = known.actions.and_then(|a| a.dividends.get(event.index));
                if let Some(dividend) = found {
                    title(ui, tr!("Dividend"), upcoming);
                    self::dividend(ui, dividend);
                }
            }
            EventKind::Split => {
                let found = known.actions.and_then(|a| a.splits.get(event.index));
                if let Some(split) = found {
                    title(ui, tr!("Split"), upcoming);
                    self::split(ui, split);
                }
            }
        }
    }
    let earlier = events.len().saturating_sub(MAX_SHOWN);
    if earlier > 0 {
        ui.add_space(6.0);
        ui.label(kit::text(
            tr_n!(
                earlier,
                "One earlier event. Zoom in to see it on its own.",
                "{count} earlier events. Zoom in to separate them."
            ),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    }
    if !pinned {
        return None;
    }
    let shows = |kind| events.iter().any(|event| event.kind == kind);
    let symbol = known.symbol;
    let mut place = None;
    // Earnings need the company: without one the page they would open has nothing to list.
    if shows(EventKind::Earnings) && known.company.is_some() {
        ui.add_space(8.0);
        let label = tr!("See all {symbol} earnings", symbol = symbol);
        if kit::sheet_button(ui, &label, false, true).clicked() {
            place = Some(Place::page(Page::Earnings));
        }
    }
    if shows(EventKind::Dividend) {
        ui.add_space(8.0);
        let label = tr!("More {symbol} dividends", symbol = symbol);
        if kit::sheet_button(ui, &label, false, true).clicked() {
            place = Some(Place::page(Page::Dividends));
        }
    }
    place
}

fn title(ui: &mut Ui, name: &str, upcoming: bool) {
    ui.horizontal(|ui| {
        ui.label(kit::text(
            name,
            kit::size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        if upcoming {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(kit::text(
                    tr!("Upcoming"),
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
        }
    });
    ui.add_space(6.0);
}

fn row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(kit::text(
            label,
            kit::size::CALLOUT,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(kit::text(
                value,
                kit::size::CALLOUT,
                kit::MEDIUM,
                theme::text_primary(),
            ));
        });
    });
    ui.add_space(3.0);
}

/// A date the provider may not have given.
fn optional(day: Option<Day>) -> String {
    day.map_or_else(not_provided, date)
}

fn not_provided() -> String {
    tr!("Not provided").to_owned()
}

/// Results announced by an 8-K are earnings; without one only a filing is known, and it is not
/// called an announcement.
fn results_title(release: &ResultsRelease) -> &'static str {
    if release.announcement.is_some() {
        tr!("Earnings")
    } else {
        tr!("Results filed")
    }
}

/// When in the trading day the SEC accepted it.
fn session_part(ms: i64) -> &'static str {
    let day = session::local_day(ms);
    if !session::is_trading_day(day) {
        tr!("Market closed")
    } else if ms < session::open_ms(day) {
        tr!("Before market open")
    } else if ms < session::close_ms(day) {
        tr!("During market hours")
    } else {
        tr!("After market close")
    }
}

fn results(ui: &mut Ui, company: Option<&CompanyFilings>, release: &ResultsRelease, pinned: bool) {
    let public = release.public_ms();
    let reported = date(new_york(public).0);
    if release.announcement.is_some() {
        row(ui, tr!("Report date"), &reported);
        row(ui, tr!("Time"), session_part(public));
    } else {
        row(ui, tr!("Filing date"), &reported);
    }
    let period = release
        .period_end()
        .map_or_else(|| tr!("Not yet reported").to_owned(), date);
    row(ui, tr!("Period ending"), &period);
    if let Some(annual) = release.is_annual() {
        let kind = if annual {
            tr!("Annual report")
        } else {
            tr!("Interim report")
        };
        row(ui, tr!("Report"), kind);
    }
    let filing = release.report.as_ref().or(release.announcement.as_ref());
    if let (true, Some(company), Some(filing)) = (pinned, company, filing) {
        ui.add_space(3.0);
        let label = tr!("Open SEC filing ({form})", form = filing.form);
        link(ui, &label, &filing.document_url(company.cik));
    }
}

fn dividend(ui: &mut Ui, dividend: &Dividend) {
    row(
        ui,
        tr!("Amount"),
        &labels::dividend_amount(&dividend.payment),
    );
    row(ui, tr!("Type"), labels::dividend_kind(&dividend.payment));
    row(ui, tr!("Ex-dividend date"), &date(dividend.ex_date));
    // Alpaca's corporate actions carry no declaration date.
    row(ui, tr!("Declaration date"), &not_provided());
    row(ui, tr!("Record date"), &optional(dividend.record_date));
    row(ui, tr!("Payment date"), &optional(dividend.payable_date));
}

fn split(ui: &mut Ui, split: &Split) {
    row(
        ui,
        tr!("Ratio"),
        &text::ratio(split.old_shares, split.new_shares),
    );
    let kind = if split.is_reverse() {
        tr!("Reverse split")
    } else {
        tr!("Forward split")
    };
    row(ui, tr!("Type"), kind);
    row(ui, tr!("Effective date"), &date(split.ex_date));
    row(ui, tr!("Announcement date"), &not_provided());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_on_a_holiday_found_the_market_closed() {
        // Good Friday, 3 April 2026, at noon in New York.
        let noon = degenview_market_core::calendar::days_from_civil(2026, 4, 3) * 86_400_000
            + 16 * 3_600_000;
        assert_eq!(session_part(noon), "Market closed");
    }
}
