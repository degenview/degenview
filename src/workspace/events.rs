//! Events on this tab's charts: handing each card its security's dividends, splits and results, or
//! the releases of its market's economies, from the shared services, and what the settings sheet
//! says when they cannot be had.

use super::{ChartWorkspace, WorkspaceAction};
use crate::host::calendar::CalendarHost;
use crate::host::fundamentals::FundamentalsHost;
use crate::model::chart::events::EventMarkers;
use crate::ui::ChartCard;
use degenview_calendar::concern;
use degenview_fundamentals::{Error, Part, Priority};
use degenview_market_core::InstrumentId;
use eframe::egui;

impl ChartWorkspace {
    /// The stocks whose financials an event popover or the watchlist's detail card asked for.
    pub(super) fn take_financials_requests(&mut self) -> Vec<WorkspaceAction> {
        let from_card = self
            .watchlist_pane
            .take_financials_request()
            .map(|(instrument, place)| WorkspaceAction::OpenFinancials(instrument, Some(place)));
        self.charts
            .iter_mut()
            .filter_map(|chart| {
                chart.chart.take_financials_request().map(|place| {
                    let instrument = InstrumentId::new(chart.source, &chart.symbol);
                    WorkspaceAction::OpenFinancials(instrument, Some(place))
                })
            })
            .chain(from_card)
            .collect()
    }

    pub fn set_calendar(&mut self, host: &CalendarHost) {
        if self.calendar.is_none() {
            self.calendar = Some(host.clone());
        }
    }

    /// The charts whose marker menu asked for the Events page of their settings.
    pub(super) fn take_event_settings_requests(&mut self) {
        let asked = self
            .charts
            .iter_mut()
            .filter_map(|chart| {
                chart
                    .chart
                    .take_events_settings_request()
                    .then_some(chart.id)
            })
            .last();
        if let Some(chart_id) = asked {
            self.settings_state.tab = crate::ui::chart::settings::Tab::Events;
            self.settings_chart = Some(chart_id);
        }
    }

    /// The service every window shares; without one (no folder to cache in) charts mark nothing.
    pub fn set_fundamentals(&mut self, host: Option<&FundamentalsHost>) {
        if self.fundamentals.is_none() {
            self.fundamentals = host.cloned();
        }
    }
}

/// What a chart marking `shown` needs, so that a chart with every marker off costs no request.
fn parts(shown: EventMarkers) -> Vec<Part> {
    let actions = shown.actions().then_some(Part::Actions);
    let filings = shown.earnings.then_some(Part::Filings);
    actions.into_iter().chain(filings).collect()
}

/// Gives a card what is known of its market.
pub(super) fn feed(
    host: Option<&FundamentalsHost>,
    ctx: &egui::Context,
    card: &mut ChartCard,
    instrument: &InstrumentId,
    focused: bool,
) {
    let priority = if focused {
        Priority::Interactive
    } else {
        Priority::Visible
    };
    let parts = parts(card.appearance().canvas.events);
    let snapshot = host
        .filter(|_| !parts.is_empty())
        .and_then(|host| host.view(ctx, instrument, &parts, priority));
    let (actions, company) = snapshot.map_or((None, None), |snapshot| {
        (
            snapshot.actions.data.map(|dataset| dataset.value),
            snapshot.filings.data.map(|dataset| dataset.value),
        )
    });
    card.set_corporate_events(actions, company);
}

/// Gives a card the releases of its market's economies. A chart that marks none asks for none.
pub(super) fn feed_releases(
    host: Option<&CalendarHost>,
    ctx: &egui::Context,
    card: &mut ChartCard,
    instrument: &InstrumentId,
) {
    let offer = concern::offered(instrument.source, &instrument.symbol);
    let shown = card.appearance().canvas.events.resolved(offer);
    let countries = if shown.economic {
        concern::countries(instrument.source, &instrument.symbol)
    } else {
        Vec::new()
    };
    let releases = host
        .filter(|_| !countries.is_empty())
        .map(|host| host.view(ctx, shown.lowest_marked()).events);
    card.set_releases(releases, countries);
}

/// Why `instrument`'s events could not be loaded, for the page that explains it: each reason
/// once. Only what the charts asked for can have failed, so this asks for nothing.
pub(super) fn load_errors(
    host: Option<&FundamentalsHost>,
    ctx: &egui::Context,
    instrument: &InstrumentId,
) -> Vec<Error> {
    let Some(snapshot) = host.and_then(|host| host.known(ctx, instrument)) else {
        return Vec::new();
    };
    let mut errors: Vec<Error> = Vec::new();
    for error in [snapshot.actions.error, snapshot.filings.error]
        .into_iter()
        .flatten()
    {
        if !errors.contains(&error) {
            errors.push(error);
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_fundamentals::testing::{
        FakeAlpaca, FakeContact, FakeTransport, ManualClock, TempDir,
    };
    use degenview_fundamentals::{Config, Fundamentals, Symbol};
    use degenview_market_core::DataSource;
    use std::sync::Arc;

    /// The settings sheet says why events are missing. Opening it, whatever for, asks nobody:
    /// what a chart marks is all that is ever asked for.
    #[test]
    fn saying_why_events_are_missing_asks_for_nothing() {
        let cache = TempDir::new();
        let transport = Arc::new(FakeTransport::new());
        let service = Fundamentals::new(Config {
            cache_dir: cache.path().to_path_buf(),
            transport: transport.clone(),
            alpaca: Arc::new(FakeAlpaca::new(true)),
            sec: Arc::new(FakeContact::new(true)),
            product: "DegenView/test".into(),
            clock: Arc::new(ManualClock::at(1_800_000_000_000)),
            on_change: Arc::new(|| {}),
        });
        let host = FundamentalsHost::over(service.clone());
        let stock = InstrumentId::new(DataSource::Alpaca, "AAPL");
        assert!(load_errors(Some(&host), &egui::Context::default(), &stock).is_empty());
        let known = service.snapshot(&Symbol::new("AAPL").expect("a symbol"));
        assert!(!known.actions.loading && !known.filings.loading);
        assert!(transport.sent().is_empty());
    }
}
