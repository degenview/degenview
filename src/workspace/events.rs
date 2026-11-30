//! Corporate events on this tab's stock charts: handing each card its security's dividends, splits
//! and results from the shared service, and what the settings sheet says when they cannot be had.

use super::{ChartWorkspace, WorkspaceAction};
use crate::host::fundamentals::FundamentalsHost;
use crate::model::chart::events::EventMarkers;
use crate::ui::ChartCard;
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

/// Why `instrument`'s events could not be loaded, for the page that explains it: each reason
/// once.
pub(super) fn load_errors(
    host: Option<&FundamentalsHost>,
    ctx: &egui::Context,
    instrument: &InstrumentId,
) -> Vec<Error> {
    let parts = [Part::Actions, Part::Filings];
    let Some(snapshot) =
        host.and_then(|host| host.view(ctx, instrument, &parts, Priority::Interactive))
    else {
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
